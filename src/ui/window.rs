//! The main window: title bar, navigation, pages, and the layers above them.
//!
//! [`MainView`] owns no information.
//! It mounts what the state asks for and moves the focus when a page or a layer changes.
//! Everything else goes to the controller.
//! Pages are created when they are first shown and live as long as the window.

mod caption;
mod drop;
pub(super) mod pointer;
pub(super) mod second_press;
mod title;

use std::{rc::Rc, time::Duration};

use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable,
    Global, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent, ParentElement as _,
    PlatformDisplay, Render, StyleRefinement, Styled as _, Subscription, Task, TestSupportExt as _,
    Window, WindowBounds, WindowOptions, actions,
    base::cached_unless_a11y,
    component::{Root, TitleBar, v_flex},
    div, px, size,
};

use super::{
    assets,
    capture::CapturePage,
    changes::Setting,
    dialogs::Dialogs,
    follow_system,
    history::HistoryPage,
    messages,
    motion::{Pulse, Restraint},
    settings::SettingsPage,
    setup::{Passage, SetupView},
    theme::{self, Palette as _, TypeRoles as _},
    voice,
    widgets::{
        Named,
        bench::Arrival,
        commands::{
            self, Command, CopyCapture, DeleteCapture, OpenCapture, ShowCaptureInFolder,
            UploadCapture, WINDOW,
        },
        reach,
    },
};
use crate::app::{desktop::Desktop, placement::Placement, shell, state::Page};

/// Added while the Capture page is shown.
const CAPTURE: &str = "CapturePage";

/// Until a screen reader has read the new window. What is in it from the start is not news.
const INTRODUCTION: Duration = Duration::from_millis(500);

/// A screen reader stops in the middle of a word when the focus moves.
const FOCUS_SETTLES: Duration = Duration::from_millis(200);

actions!(
    sharer,
    [
        /// Go to the Capture page.
        ShowCapture,
        /// Go to the History page.
        ShowHistory,
        /// Go to the Settings page.
        ShowSettings,
        /// Go to the search field of the history.
        Search,
        /// Save the draft of the settings.
        Save,
        /// Open or close the loupe on the bench.
        Inspect,
        /// Copy the color under the loupe.
        CopyColor,
    ]
);

/// Register the shortcuts that work in the whole window.
pub(super) fn bind_keys(cx: &mut App) {
    let [capture, history, settings, comma, search, save] = if cfg!(target_os = "macos") {
        ["cmd-1", "cmd-2", "cmd-3", "cmd-,", "cmd-f", "cmd-s"]
    } else {
        ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-,", "ctrl-f", "ctrl-s"]
    };

    cx.bind_keys([
        KeyBinding::new(capture, ShowCapture, Some(WINDOW)),
        KeyBinding::new(history, ShowHistory, Some(WINDOW)),
        KeyBinding::new(settings, ShowSettings, Some(WINDOW)),
        KeyBinding::new(comma, ShowSettings, Some(WINDOW)),
        KeyBinding::new(search, Search, Some(WINDOW)),
        KeyBinding::new(save, Save, Some(WINDOW)),
        KeyBinding::new("i", Inspect, Some(CAPTURE)),
        KeyBinding::new("c", CopyColor, Some(CAPTURE)),
    ]);
    commands::bind_keys(cx);
}

/// How the main window is created on this platform.
///
/// `can_blend` tells whether a compositor mixes transparent windows with the desktop.
/// Only then the window can draw its own rounded frame on Linux.
///
/// The window comes back to its last place, as long as the display of that place is there.
/// Otherwise it stands in the middle of the main display.
pub(crate) fn window_options(
    can_blend: bool,
    placement: Option<&Placement>,
    cx: &App,
) -> WindowOptions {
    use gpui_kit::{WindowBackgroundAppearance, WindowDecorations};

    // Wayland names no main display. Its compositor limits and places windows on its own.
    let main_display = cx.primary_display();
    let is_free = main_display.is_none();
    let last_display = placement
        .filter(|_| !is_free)
        .and_then(|placement| display_named(&placement.display, cx));
    let display_id = last_display.as_ref().map(|display| display.id());
    let room = last_display
        .or(main_display)
        .map(|display| display.visible_bounds());
    let limit = room.map_or(size(px(1000.), px(680.)), |room| room.size);
    // Larger text needs a larger window, as far as the screen has room for it.
    let grown = |width, height| size(cx.grown(px(width)), cx.grown(px(height))).min(&limit);
    let least = grown(640., 460.).max(&size(px(640.), px(460.)));
    let extent = grown(1000., 680.).max(&least);
    let bounds = placement
        .filter(|_| is_free || display_id.is_some())
        .and_then(|placement| placement.within(room, least))
        .unwrap_or_else(|| Bounds::centered(display_id, extent, cx));
    let window_bounds = if placement.is_some_and(|placement| placement.is_maximized) {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    let mut options = WindowOptions {
        window_bounds: Some(window_bounds),
        display_id,
        window_min_size: Some(least),
        app_id: Some("sharer".to_owned()),
        icon: assets::window_icon(),
        ..TitleBar::window_options()
    };

    if let Some(titlebar) = &mut options.titlebar {
        titlebar.title = Some("ShareR".into());
        titlebar.traffic_light_position = Some(title::TRAFFIC_LIGHTS);
    }

    if cfg!(target_os = "linux") {
        let (background, decorations) = if can_blend {
            (
                WindowBackgroundAppearance::Transparent,
                WindowDecorations::Client,
            )
        } else {
            (
                WindowBackgroundAppearance::Opaque,
                WindowDecorations::Server,
            )
        };

        options.window_background = background;
        options.window_decorations = Some(decorations);
    }

    options
}

fn display_named(name: &str, cx: &App) -> Option<Rc<dyn PlatformDisplay>> {
    let has_name = |display: &Rc<dyn PlatformDisplay>| {
        display.uuid().is_ok_and(|uuid| uuid.to_string() == name)
    };

    cx.displays().into_iter().find(has_name)
}

/// Open the history with one record selected. Nothing happens in other windows.
pub(super) fn show_in_history(entry_id: i64, window: &mut Window, cx: &mut App) {
    if let Some(view) = main_view(window, cx) {
        shell::act(cx, |desktop| desktop.show_page(Page::History));
        view.update(cx, |view, cx| {
            let history = view.history(window, cx);

            history.update(cx, |history, cx| history.reveal(entry_id, window, cx));
        });
    }
}

/// Open the settings at one of them, with the focus on it. Nothing happens in other windows.
pub(super) fn show_setting(setting: Setting, window: &mut Window, cx: &mut App) {
    if let Some(view) = main_view(window, cx) {
        view.update(cx, |view, cx| {
            // A new page only hears of what happens after it was made.
            let settings = view.settings(window, cx);

            settings.update(cx, |settings, cx| settings.lead_to(setting, window, cx));
        });
    }
}

/// Say that a recording runs, from the main window while it is hidden.
pub(crate) fn tell_of_recording(window: &mut Window, cx: &mut App) {
    let Some(view) = main_view(window, cx).filter(|_| window.is_a11y_active()) else {
        return;
    };
    let is_news = view.update(cx, |view, cx| voice::tell_step(&view.desktop, cx));

    // The system asks no hidden window for a frame. This one goes only to the screen reader.
    if is_news {
        window.refresh();
        window.draw(cx).clear(cx);
    }
}

/// Bring up the main window with the settings at one of them. A slip has no view of it.
pub(super) fn bring_up_setting(setting: Setting, cx: &mut App) {
    cx.default_global::<WantedSetting>().0 = Some(setting);
    shell::act(cx, Desktop::open_settings);
}

/// Where the main window goes as soon as it hears from the controller.
#[derive(Debug, Default)]
struct WantedSetting(Option<Setting>);

impl Global for WantedSetting {}

fn main_view(window: &Window, cx: &App) -> Option<Entity<MainView>> {
    window
        .root::<Root>()
        .flatten()
        .and_then(|root| root.read(cx).view().clone().downcast::<MainView>().ok())
}

/// Everything inside the main window.
#[derive(Debug)]
pub(crate) struct MainView {
    desktop: Entity<Desktop>,
    /// Holds the focus while nothing else does, so that shortcuts always work.
    focus: FocusHandle,
    /// Where the focus returns when a layer over the page closes.
    navigation: FocusHandle,
    /// The page that has been entered. The state may already name another one.
    page: Page,
    capture: Entity<CapturePage>,
    history: Option<Entity<HistoryPage>>,
    settings: Option<Entity<SettingsPage>>,
    setup: Option<Entity<SetupView>>,
    /// A setup on its way, over a page or away from it.
    passage: Option<Passage>,
    /// The window shows a page, or has shown one before the setup came.
    has_page: bool,
    dialogs: Dialogs,
    messages: Entity<messages::Layer>,
    clock: Pulse,
    /// Writing a capture is not worth a word in the bar unless it takes long.
    restraint: Restraint,
    files: drop::Held,
    /// The focus is on its way into a page that has just come.
    held_focus: Option<FocusHandle>,
    /// The window has been introduced, so a screen reader hears what is new in it.
    is_introduced: bool,
    /// What is new, until the focus has settled.
    speech: Option<Task<()>>,
    _subscriptions: [Subscription; 6],
}

impl MainView {
    /// Mount the current state. The window can be a new one for an old state.
    pub(crate) fn new(
        desktop: Entity<Desktop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();

        theme::begin(&desktop, window, cx);
        let subscriptions = [
            cx.observe_in(&desktop, window, |view, _, window, cx| {
                view.follow(window, cx);
            }),
            cx.observe_window_appearance(window, |view, window, cx| {
                follow_system(cx);
                theme::begin(&view.desktop, window, cx);
            }),
            cx.observe_window_activation(window, |view, window, cx| {
                if window.is_window_active() {
                    follow_system(cx);
                    // A contrast theme can be dark or light by itself.
                    theme::begin(&view.desktop, window, cx);
                    shell::window_activated(window, cx);
                }
            }),
            cx.observe_window_bounds(window, |_, _, cx| shell::window_moved(cx)),
            cx.observe_displays(|_, cx| shell::act(cx, Desktop::displays_changed)),
            cx.on_focus_lost(window, |view, window, cx| {
                if view.held_focus.is_none() {
                    view.resting_focus(window, cx).focus(window, cx);
                }
            }),
        ];
        // A window that opens with the setup never shows a page before it.
        let setup = desktop
            .read(cx)
            .state
            .wizard
            .visible
            .then(|| cx.new(|cx| SetupView::new(desktop.clone(), window, cx)));

        let first_focus = setup
            .as_ref()
            .map_or_else(|| focus.clone(), |setup| setup.focus_handle(cx));
        let mut view = Self {
            page: desktop.read(cx).state.page,
            navigation: cx.focus_handle(),
            capture: cx.new(|cx| CapturePage::new(desktop.clone(), window, cx)),
            history: None,
            settings: None,
            setup,
            passage: None,
            has_page: false,
            dialogs: Dialogs::new(cx),
            messages: cx.new(|cx| messages::Layer::new(window, cx)),
            clock: Pulse::default(),
            restraint: Restraint::default(),
            files: drop::Held::default(),
            held_focus: None,
            is_introduced: false,
            speech: None,
            desktop,
            focus,
            _subscriptions: subscriptions,
        };

        // A window can open on any page, for example where the last one was closed.
        view.mount(window, cx);
        first_focus.focus(window, cx);
        // Messages and dialogs belong to the root view, which exists only after this one.
        cx.defer_in(window, Self::follow);
        voice::begin(&view.desktop, cx);
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(INTRODUCTION).await;
            let _ = view.update(cx, |view, cx| {
                view.is_introduced = true;
                view.speak(cx);
            });
        })
        .detach();

        view
    }

    /// Tell a screen reader what is new.
    fn speak(&self, cx: &mut Context<Self>) {
        if voice::sync(&self.desktop, cx) {
            cx.notify();
        }
    }

    /// Tell it in a moment. What moves the focus along with the news would interrupt them.
    fn speak_soon(&mut self, cx: &mut Context<Self>) {
        if !self.is_introduced || !voice::has_changed(&self.desktop, cx) {
            return;
        }

        self.speech = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(FOCUS_SETTLES).await;
            let _ = view.update(cx, |view, cx| view.speak(cx));
        }));
    }

    /// The controller has changed. Bring the mounted parts in line with it.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        theme::follow(&self.desktop, window, cx);
        self.follow_setup(window, cx);
        // A menu that asked closes first, so that its button gets the focus back afterwards.
        cx.defer_in(window, |view, window, cx| {
            view.dialogs.sync(&view.desktop, window, cx);
        });
        messages::sync(&self.desktop, cx);
        self.speak_soon(cx);
        self.go_to_wanted_setting(window, cx);

        let state = &self.desktop.read(cx).state;
        let (page, is_short) = (state.page, state.work.is_short());

        self.restraint.follow(is_short, cx);

        if page != self.page {
            self.enter(page, window, cx);
        }

        cx.notify();
    }

    /// Whatever covers the page has to be answered first.
    fn go_to_wanted_setting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = cx.default_global::<WantedSetting>().0.take();
        let state = &self.desktop.read(cx).state;
        let is_free = !state.wizard.visible && state.confirmation.is_none();

        if let Some(setting) = wanted.filter(|_| is_free) {
            let settings = self.settings(window, cx);

            settings.update(cx, |settings, cx| settings.lead_to(setting, window, cx));
        }
    }

    fn follow_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_visible = self.desktop.read(cx).state.wizard.visible;

        if is_visible == self.setup.is_some() {
            return;
        }

        let desktop = self.desktop.clone();

        self.passage = self
            .setup
            .take()
            .and_then(|setup| SetupView::leave(setup, cx));
        self.setup = is_visible.then(|| cx.new(|cx| SetupView::new(desktop, window, cx)));

        cx.defer_in(window, Self::hold_focus);

        let Some(setup) = &self.setup else {
            return self.after_setup(cx).focus(window, cx);
        };

        setup.focus_handle(cx).focus(window, cx);
        messages::make_room(cx);

        if self.has_page {
            self.passage = SetupView::enter(setup.clone(), cx);
        }
    }

    /// Whoever came from a button of the settings goes on there.
    fn after_setup(&self, cx: &mut App) -> FocusHandle {
        self.settings
            .as_ref()
            .filter(|_| self.page == Page::Settings)
            .and_then(|settings| settings.update(cx, SettingsPage::way_back))
            .unwrap_or_else(|| self.navigation.clone())
    }

    /// Show another page. The focus follows unless it is in the title bar.
    fn enter(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let arrival = self.departure(page, cx);
        let way_back = self.way_back(page, cx);

        self.capture
            .update(cx, |capture, cx| capture.expect(arrival, cx));

        // Without a press of Tab the focus still rests on the frame.
        let was_inside =
            self.focus.is_focused(window) || self.page_focus(cx).contains_focused(window, cx);

        self.page = page;
        self.mount(window, cx);

        if let Some(((entry_id, arrival), history)) = way_back.zip(self.history.as_ref()) {
            history.update(cx, |history, cx| history.expect(entry_id, arrival, cx));
        }

        if was_inside {
            self.page_focus(cx).focus(window, cx);
        }

        // Whatever brought the page may still move the focus to something in it.
        cx.defer_in(window, Self::hold_focus);
    }

    /// Let the focus reach a new page only after the page itself.
    ///
    /// A screen reader that hears of both at once reads whatever it finds first, or nothing.
    /// Everybody else can type at once.
    fn hold_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = window
            .focused(cx)
            .filter(|focus| window.is_a11y_active() && !focus.is_rendered(window));

        if next.is_some() {
            self.held_focus = next;
            window.blur(cx);
        }
    }

    /// The page has been drawn. Nobody else has taken the focus in the meantime, or it stays there.
    fn release_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.held_focus.take();

        if let Some(focus) = held.filter(|_| window.focused(cx).is_none()) {
            focus.focus(window, cx);
        }
    }

    /// The picture of the record that was just opened. It travels to the Capture page.
    fn departure(&self, page: Page, cx: &App) -> Option<Arrival> {
        let history = self.history.as_ref()?;
        let entry_id = self.desktop.read(cx).state.latest.receipt.entry_id;

        if (self.page, page) != (Page::History, Page::Capture) {
            return None;
        }

        history.read(cx).departure(entry_id)
    }

    /// The picture on the bench with its record. It travels back to the history.
    fn way_back(&self, page: Page, cx: &App) -> Option<(i64, Arrival)> {
        if (self.page, page) != (Page::Capture, Page::History) {
            return None;
        }

        self.capture.read(cx).departure(cx)
    }

    /// A shortcut leads into the page, wherever the focus was before.
    fn jump(&self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page_focus(cx).focus(window, cx);
        // The focus follows into the new page as soon as the controller has shown it.
        go_to(page, cx);
    }

    fn mount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Capture => {}

            Page::History => {
                self.history(window, cx);
            }

            Page::Settings => {
                self.settings(window, cx);
            }
        }
    }

    fn settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<SettingsPage> {
        let desktop = &self.desktop;

        self.settings
            .get_or_insert_with(|| cx.new(|cx| SettingsPage::new(desktop.clone(), window, cx)))
            .clone()
    }

    fn history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<HistoryPage> {
        let desktop = &self.desktop;

        self.history
            .get_or_insert_with(|| cx.new(|cx| HistoryPage::new(desktop.clone(), window, cx)))
            .clone()
    }

    /// Where the focus goes when the element that held it is gone.
    ///
    /// The next press of Tab then leads into the page instead of to the title bar.
    fn resting_focus(&self, window: &Window, cx: &App) -> FocusHandle {
        match (&self.setup, self.page, &self.history) {
            (Some(setup), ..) => setup.focus_handle(cx),
            (None, Page::Capture, _) => self.capture.read(cx).resting_focus(window, cx).clone(),
            (None, Page::History, Some(history)) => history.read(cx).resting_focus(window).clone(),
            _ => self.page_focus(cx),
        }
    }

    fn page_focus(&self, cx: &App) -> FocusHandle {
        match (self.page, &self.history, &self.settings) {
            (Page::History, Some(history), _) => history.focus_handle(cx),
            (Page::Settings, _, Some(settings)) => settings.focus_handle(cx),
            _ => self.capture.focus_handle(cx),
        }
    }

    fn search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        let history = self.history(window, cx);

        // The controller tells this view about the new page only after this handler.
        go_to(Page::History, cx);
        cx.defer_in(window, move |_, window, cx| {
            history.update(cx, |history, cx| history.focus_search(window, cx));
        });
    }

    /// Works while the settings are shown, and leads to what is wrong with them.
    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if let (Page::Settings, Some(settings)) = (self.page, &self.settings) {
            settings.update(cx, |settings, cx| settings.save(window, cx));
        }
    }

    /// Keys that nothing with the focus has used scroll the settings.
    ///
    /// The other pages have lists, which use these keys themselves.
    fn scroll(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let (Page::Settings, Some(settings)) = (self.page, &self.settings) {
            settings.update(cx, |settings, cx| settings.scroll_with(event, window, cx));
        }
    }

    /// A key asks for something that concerns the selected capture of the page.
    fn perform(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match (self.page, &self.history) {
            (Page::Capture, _) => self
                .capture
                .update(cx, |page, cx| page.perform(command, window, cx)),

            (Page::History, Some(history)) => {
                history.update(cx, |page, cx| page.perform(command, window, cx));
            }

            (Page::History | Page::Settings, _) => {}
        }
    }

    fn content(&self, window: &Window) -> AnyElement {
        // An untouched page is not laid out again when only the title bar changes.
        // For a screen reader it is, because a page that is not would be missing for it.
        let cached = |view: AnyView| {
            cached_unless_a11y(view, StyleRefinement::default().size_full(), window)
        };

        match (self.page, &self.history, &self.settings) {
            (Page::History, Some(history), _) => cached(history.clone().into()),
            (Page::Settings, _, Some(settings)) => cached(settings.clone().into()),
            _ => self.capture.clone().into_any_element(),
        }
    }

    fn key_context(&self) -> &'static str {
        const CAPTURE_IN_WINDOW: &str = "ShareR CapturePage";

        debug_assert_eq!(
            CAPTURE_IN_WINDOW,
            format!("{WINDOW} {CAPTURE}"),
            "the bindings of the page have to be active on it"
        );

        if self.page == Page::Capture {
            CAPTURE_IN_WINDOW
        } else {
            WINDOW
        }
    }
}

/// Receive the keys for the selected capture for whichever page is shown.
fn with_capture_keys(view: Named, cx: &Context<MainView>) -> Named {
    view.on_action(cx.listener(|view, _: &CopyCapture, window, cx| {
        view.perform(Command::Copy, window, cx);
    }))
    .on_action(cx.listener(|view, _: &UploadCapture, window, cx| {
        view.perform(Command::Upload, window, cx);
    }))
    .on_action(cx.listener(|view, _: &OpenCapture, window, cx| {
        view.perform(Command::Open, window, cx);
    }))
    .on_action(cx.listener(|view, _: &ShowCaptureInFolder, window, cx| {
        view.perform(Command::ShowInFolder, window, cx);
    }))
    .on_action(cx.listener(|view, _: &DeleteCapture, window, cx| {
        view.perform(Command::Delete, window, cx);
    }))
}

/// Escape closes a message when nothing with the focus has another use for it.
fn put_away(event: &KeyDownEvent, cx: &mut App) {
    if messages::is_escape(event) && messages::put_away(cx) {
        cx.stop_propagation();
    }
}

/// Open another page.
fn go_to(page: Page, cx: &mut App) {
    shell::act(cx, |desktop| desktop.show_page(page));
}

impl Focusable for MainView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // This frame shows the page, and the next one the focus in it.
        if self.held_focus.is_some() {
            cx.defer_in(window, Self::release_focus);
        }

        let t = cx.tk();
        let frame = v_flex()
            .id("main-window")
            .test_support()
            .size_full()
            .items_stretch()
            .bg(t.chassis)
            .text_color(t.ink)
            .t_body();
        // What follows the keys, the pointer, and the voice is the same on every page.
        let frame = frame
            .track_focus(&self.focus)
            .on_key_down(|event, _, cx| put_away(event, cx))
            .child(reach::follow())
            .child(pointer::follow_exit(&self.desktop))
            .children(voice::regions(cx));

        self.passage.take_if(|passage| passage.is_over());

        if let Some(passage) = &mut self.passage {
            passage.advance(window, cx);
        }

        if let (Some(setup), None) = (&self.setup, &self.passage) {
            let progress = setup.read(cx).progress();

            return frame
                .child(title::plain_title_bar(progress, window, cx))
                .child(div().flex_1().min_h_0().child(setup.clone()))
                .child(self.messages.clone());
        }

        self.has_page = true;

        let content = self.drop_area(self.content(window), window, cx);
        let content = match &self.passage {
            Some(passage) => passage.over(content, window, cx).into_any_element(),
            None => content.into_any_element(),
        };

        // It is still on its way, but it has the window already.
        if self.setup.is_some() {
            return frame
                .child(self.title_bar(window, cx))
                .child(content)
                .child(self.messages.clone());
        }

        let pages = frame
            .key_context(self.key_context())
            .on_action(cx.listener(|view, _: &ShowCapture, window, cx| {
                view.jump(Page::Capture, window, cx);
            }))
            .on_action(cx.listener(|view, _: &ShowHistory, window, cx| {
                view.jump(Page::History, window, cx);
            }))
            .on_action(cx.listener(|view, _: &ShowSettings, window, cx| {
                view.jump(Page::Settings, window, cx);
            }))
            .on_action(cx.listener(Self::search))
            .on_action(cx.listener(Self::save))
            .on_key_down(cx.listener(Self::scroll));

        with_capture_keys(drop::with_bench_keys(pages, cx), cx)
            .child(self.title_bar(window, cx))
            .child(content)
            .child(self.messages.clone())
    }
}
