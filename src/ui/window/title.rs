//! The title bar: logo, navigation, running work, and where new captures go.

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Decorations, Div, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, Point, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
    component::{
        Sizable as _, TitleBar,
        button::{Button, ButtonVariants as _},
        h_flex,
        tab::{Tab, TabBar},
        tooltip::Tooltip,
    },
    div, img,
    prelude::FluentBuilder as _,
    px, rems, transparent_black,
};

use super::{MainView, caption, go_to};
use crate::{
    app::{
        desktop::Desktop,
        shell,
        state::{Page, UiState, Work},
    },
    ui::{
        assets::{Lucide, MARK},
        motion::Beat,
        number::clock,
        setup::Passage,
        theme::{Palette as _, TypeRoles as _, layout, radius, tabular},
        widgets::{actions::quiet_icon, destination::Destination, reach},
        words,
    },
};

/// Lowers the names of the pages to the middle of the bar.
///
/// The kit makes room for the mark below them, which would raise them by one pixel.
const LEVEL: Pixels = px(1.);
/// Room between the name of a page and the focus ring of the kit.
const RING: Pixels = px(6.);

/// Everywhere else the system or the kit draws the buttons of the window.
const HAS_CAPTION: bool = cfg!(windows);

/// Centered in the bar, at the outer margin of every page.
pub(super) const TRAFFIC_LIGHTS: Point<Pixels> = Point {
    x: px(16.),
    y: px(15.),
};

const PAGES: [(Page, &str); 3] = [
    (Page::Capture, "Capture"),
    (Page::History, "History"),
    (Page::Settings, "Settings"),
];

impl MainView {
    pub(super) fn title_bar(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let desktop = self.desktop.read(cx);
        let is_compact = layout::is_narrow(window);
        let is_elsewhere = self.page != Page::Capture;
        // The setup takes the navigation away, and the page brings it back.
        let presence = self.passage.as_ref().map_or(1., Passage::navigation);
        let progress = self.passage.as_ref().map(|passage| passage.progress(cx));
        let clarity = progress.as_ref().map(|(_, clarity)| *clarity);
        let destination = Destination::new(desktop, is_compact);
        let is_shown = is_elsewhere && !self.restraint.holds(cx);
        let running = (is_shown && !is_sent_in_a_row(&desktop.state))
            .then(|| running_work(&desktop.state, cx))
            .flatten();
        let beat = match &desktop.state.work {
            Work::Recording(recording) if is_elsewhere => {
                Some(Beat::SecondsSince(recording.started))
            }

            _ => None,
        };
        let controls = reach::beside(h_flex())
            .gap(px(8.))
            .min_w_0()
            .children(running)
            .child(destination);

        self.clock.set(beat, cx);

        // While the setup is there, nobody leaves it through the bar.
        let is_guarded = self.setup.is_some();
        let guard = || is_guarded.then(|| div().absolute().inset_0().occlude());
        let bar = bar(window)
            .child(
                logo(!is_compact, cx)
                    .relative()
                    // In a small window only the setup has room for the name.
                    .children(
                        clarity
                            .filter(|_| is_compact)
                            .map(|clarity| name(cx).absolute().left(px(31.)).opacity(clarity)),
                    ),
            )
            .child(
                own_clicks(self.navigation(cx))
                    .relative()
                    .track_focus(&self.navigation)
                    .opacity(presence)
                    .children(guard()),
            )
            // The free space moves the window, and so does a gap before its buttons.
            .child(free_space().min_w(px(12.)))
            .child(
                own_clicks(controls)
                    .relative()
                    .opacity(presence)
                    .children(guard()),
            )
            .child(div().flex_none().w(right_margin(window)))
            .children(progress.map(|(words, clarity)| {
                // It takes no room, or it would move the controls beside it.
                let step = step(words, cx).absolute().right_0().opacity(clarity);

                h_flex().relative().flex_none().h_full().child(step)
            }));

        on_hairline(bar, window, cx)
    }

    fn navigation(&self, cx: &App) -> TabBar {
        let is_dirty = self.desktop.read(cx).state.settings.dirty;
        let tabs = PAGES.map(|(page, name)| {
            let has_draft = page == Page::Settings && is_dirty;

            Tab::new()
                .px(RING)
                .rounded(radius::CONTROL)
                .aria_label(if has_draft {
                    "Settings, unsaved changes"
                } else {
                    name
                })
                // The kit puts a tab around this that does not tell its place.
                .child(
                    reach::beside(div()).child(
                        tab_face(name, page == self.page, cx)
                            .children(has_draft.then(|| draft_mark(cx))),
                    ),
                )
        });

        TabBar::new("navigation")
            .underline()
            .large()
            .border_b_0()
            .children(tabs)
            .when_some(
                PAGES.iter().position(|(page, _)| *page == self.page),
                TabBar::selected_index,
            )
            .on_click(|index, _, cx| {
                if let Some((page, _)) = PAGES.get(*index) {
                    go_to(*page, cx);
                }
            })
    }
}

/// The bar of the setup, where there is nowhere to go. `progress` names the step.
pub(super) fn plain_title_bar(progress: SharedString, window: &Window, cx: &App) -> Div {
    let bar = bar(window)
        .child(logo(true, cx))
        .child(free_space())
        .child(step(progress, cx));

    on_hairline(bar, window, cx)
}

fn free_space() -> Div {
    div().flex_1().h_full().child(reach::bar())
}

/// Which step of the setup is open.
fn step(progress: SharedString, cx: &App) -> Div {
    div()
        .flex_none()
        .mr(layout::EDGE)
        .t_body()
        .whitespace_nowrap()
        .text_color(cx.tk().ink_2)
        .child(progress)
}

/// Room beside the last control. Before the buttons of the window it can be dragged.
fn right_margin(window: &Window) -> Pixels {
    let has_buttons = cfg!(windows)
        || cfg!(target_os = "linux")
            && matches!(window.window_decorations(), Decorations::Client { .. });

    if has_buttons {
        layout::EDGE
    } else {
        layout::EDGE - layout::OUTSET
    }
}

/// Draw the line under the bar below its content.
///
/// The mark of the current page lies on this line.
/// A border of the bar would push the mark up by one pixel.
fn on_hairline(bar: TitleBar, window: &Window, cx: &App) -> Div {
    let line = div()
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(1.))
        .bg(cx.tk().hairline);

    div()
        .relative()
        .flex_none()
        .child(line)
        .child(bar)
        .when(HAS_CAPTION, |bar| bar.child(caption::buttons(window, cx)))
}

fn bar(window: &Window) -> TitleBar {
    let bar = TitleBar::new()
        .h(layout::bar_height(window))
        .bg(transparent_black())
        .border_b_0()
        .on_close_window(|_, _, cx| shell::act(cx, Desktop::close_requested));

    let bar = if HAS_CAPTION {
        bar.window_controls(false).pr(caption::WIDTH)
    } else {
        bar
    };

    // The buttons of macOS stand in the padding that the bar keeps for them.
    // They leave the bar when the window fills the screen.
    if cfg!(target_os = "macos") && !window.is_fullscreen() {
        bar
    } else {
        bar.pl(layout::EDGE)
    }
}

/// Keep a press on a control from moving the window.
fn own_clicks(controls: impl IntoElement) -> Div {
    h_flex()
        .h_full()
        .min_w_0()
        .child(reach::bar())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(controls)
}

fn logo(has_name: bool, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .gap(px(9.))
        .mr(px(22.) - RING)
        .child(img(MARK).size(px(22.)))
        .when(has_name, |logo| logo.child(name(cx)))
}

fn name(cx: &App) -> Div {
    div()
        .t_section()
        .text_color(cx.tk().ink)
        .whitespace_nowrap()
        .child("ShareR")
}

fn tab_face(name: &'static str, is_current: bool, cx: &App) -> Div {
    let t = cx.tk();

    h_flex()
        .relative()
        .top(LEVEL)
        .gap(px(6.))
        .t_row()
        .text_color(if is_current { t.ink } else { t.ink_2 })
        .child(name)
}

/// Says beside the name of a page that something on it is not saved yet.
fn draft_mark(cx: &App) -> impl IntoElement + use<> {
    h_flex()
        .id("unsaved-changes")
        // The whole line answers the pointer, because the dot alone is hard to hit.
        .h_full()
        .tooltip(|window, cx| Tooltip::new("Unsaved changes").build(window, cx))
        .child(div().size(px(6.)).rounded_full().bg(cx.tk().ink))
}

/// Whether the history shows the running upload in the row of its record.
fn is_sent_in_a_row(state: &UiState) -> bool {
    let rows = &state.history.rows;

    state.page == Page::History
        && state
            .uploading_entry()
            .is_some_and(|id| rows.iter().any(|row| row.token.entry_id == id))
}

/// What runs while another page is open. It leads back to the Capture page.
fn running_work(state: &UiState, cx: &App) -> Option<AnyElement> {
    let t = cx.tk();
    let (words, color) = match &state.work {
        Work::Idle | Work::EncoderSetup | Work::ReadingClipboard => return None,

        Work::Uploading(upload) => (words::uploading(*upload), t.public_fill),

        Work::Recording(recording) => (
            format!("Recording {}", clock(recording.started.elapsed().as_secs())),
            t.local_fill,
        ),

        Work::Selecting(_) | Work::CapturingScreen | Work::Saving | Work::Encoding => {
            let headline = words::safe(&state.status.headline);

            (headline.trim_end_matches('\u{2026}').into(), t.local_fill)
        }
    };
    let words = SharedString::from(words);
    let face = h_flex()
        .gap(px(8.))
        .child(div().flex_none().size(px(8.)).rounded_full().bg(color))
        .child(
            div()
                .t_row()
                .font_features(tabular())
                .whitespace_nowrap()
                .child(words.clone()),
        );
    let chip = Button::new("running-work")
        .ghost()
        .small()
        .h(rems(1.75))
        .px(px(8.))
        .tooltip("Show on the Capture page")
        .accessibility_label(words)
        .child(face)
        .on_click(|_: &ClickEvent, _, cx| go_to(Page::Capture, cx));

    Some(
        reach::beside(h_flex())
            .id("running-work-area")
            .flex_none()
            .child(chip)
            .when(state.work.is_recording(), |chip| {
                chip.child(
                    quiet_icon("stop-recording", Lucide::CircleStop, "Stop recording")
                        .on_click(|_, _, cx| shell::act(cx, Desktop::toggle_recording)),
                )
            })
            .into_any_element(),
    )
}
