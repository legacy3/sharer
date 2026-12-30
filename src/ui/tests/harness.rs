//! The main window on a workbench: press, look, and ask what the controller made of it.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, AppContext as _, Bounds, ElementId, ElementInputHandler, InputEvent as _, MouseButton,
    MouseExitEvent, MouseMoveEvent, Pixels, Point, SharedString, TestAppContext, VisualTestContext,
    WeakEntity, Window, WindowHandle,
    base::test_support::texts,
    component::{Root, WindowExt as _},
    point, px, size,
    test::{ElementSnapshot, TestEventExt as _, TestInput, TestQueryExt as _, TestWindowExt},
};
use sharer::{
    config::{AppConfig, ShortcutConfig},
    presentation::by_system,
};

use crate::{
    app::{
        desktop::{Desktop, DesktopEvent},
        job::{FailureStage, JobResult},
        native::SlipFrame,
        picture_file::Picture,
        result::SAVED,
        shell::{
            self,
            testing::{TestDesktop, take_effects},
        },
        state::{
            Failure, JobFile, Latest, Preview, Receipt, RecordingWork, Status, Tone, UiState,
            UploadWork, Work,
        },
    },
    ui::{self, Legibility, MainView, SlipView, legibility::take_over, slip::card_size},
};

/// The shortcut that leads to the search of the history.
pub(super) const SEARCH: &str = by_system("cmd-f", "ctrl-f");
pub(super) const SELECT_ALL: &str = by_system("cmd-a", "ctrl-a");
pub(super) const PASTE: &str = by_system("cmd-v", "ctrl-v");
pub(super) const UNDO: &str = by_system("cmd-z", "ctrl-z");

/// Shortcuts that every system writes in the same way, unlike its defaults.
///
/// Each capture has other ones, so that a text with the wrong keys is found.
pub(super) fn plain_shortcuts(config: &mut AppConfig) {
    config.shortcuts = ShortcutConfig {
        region: "control+shift+F8".to_owned(),
        recording: "control+shift+F9".to_owned(),
        screen: "control+shift+F10".to_owned(),
        clipboard: String::new(),
    };
}

/// An open main window with its controller.
pub(super) struct TestApp<'a> {
    pub cx: &'a mut TestAppContext,
    pub test: TestDesktop,
    window: WindowHandle<Root>,
}

impl<'a> TestApp<'a> {
    /// Open the window in its default size for a user who finished the setup.
    pub(super) fn open(cx: &'a mut TestAppContext) -> Self {
        Self::open_with(cx, |_| {})
    }

    /// The same with other settings.
    pub(super) fn open_with(
        cx: &'a mut TestAppContext,
        change: impl FnOnce(&mut AppConfig),
    ) -> Self {
        // Tests look at the end of an animation, not at its first frame.
        cx.update(|cx| cx.set_reduce_motion(true));

        let mut app = Self::start(cx, change);

        app.settle();
        app.effects();
        app
    }

    /// The very first frame of a window in which everything moves.
    pub(super) fn first_frame(
        cx: &'a mut TestAppContext,
        change: impl FnOnce(&mut AppConfig),
    ) -> Self {
        let mut app = Self::start(cx, change);

        app.with(TestWindowExt::render_frame);
        app
    }

    fn start(cx: &'a mut TestAppContext, change: impl FnOnce(&mut AppConfig)) -> Self {
        cx.update(ui::init);

        let test = cx.update(|cx| TestDesktop::start(cx, change));
        let window = window(cx, &test);

        Self { cx, test, window }
    }

    /// Close the window and open another one over the same controller.
    pub(super) fn reopen(&mut self) {
        self.close();
        self.open_again();
    }

    /// Open another window after [`Self::close`].
    pub(super) fn open_again(&mut self) {
        self.window = window(self.cx, &self.test);
        self.settle();
    }

    /// Take the window away for a capture, and bring another one back after this.
    pub(super) fn hide_during(&mut self, happen: impl FnOnce(&mut Desktop)) {
        self.with(|window, _| window.remove_window());
        self.cx.update(|cx| {
            shell::act(cx, Desktop::window_hidden);
            shell::act(cx, happen);
        });
        self.cx.run_until_parked();
        self.window = window(self.cx, &self.test);
        self.settle();
    }

    pub(super) fn close(&mut self) {
        self.with(|window, _| window.remove_window());
        self.cx.update(|cx| shell::act(cx, Desktop::window_closed));
        self.cx.run_until_parked();
    }

    /// Close the main window, so that the desktop tells about this.
    pub(super) fn slip(&mut self, happen: impl FnOnce(&mut Desktop)) {
        self.close();
        self.cx.update(|cx| shell::act(cx, happen));
        let desktop = self.test.entity.clone();
        let card = self.cx.update(|cx| card_size(cx));

        self.window = self.cx.open_window(card, |window, cx| {
            // A test begins with the pointer in the corner, and a card waits for it on a Mac.
            let elsewhere = MouseMoveEvent {
                position: point(px(-1.), px(-1.)),
                ..MouseMoveEvent::default()
            };

            window.dispatch_event(elsewhere.to_platform_input(), cx);

            let view = cx.new(|cx| SlipView::new(desktop, SlipFrame::Native, window, cx));

            Root::new(view, window, cx)
        });
        self.settle();
    }

    /// Change the text size or the contrast of the system while the window is open.
    pub(super) fn prefer(&mut self, wishes: Legibility) {
        self.cx.update(|cx| take_over(wishes, cx));
        self.settle();
    }

    /// Give the window another size, for example the smallest one: `(640., 460.)`.
    pub(super) fn resize(&mut self, (width, height): (f32, f32)) {
        VisualTestContext::from_window(self.window.into(), self.cx)
            .simulate_resize(size(px(width), px(height)));
        self.settle();
    }

    /// Let everything that was started finish, and draw the result.
    ///
    /// A screen reader looks at every window here, and must not find anything without a name.
    #[track_caller]
    pub(super) fn settle(&mut self) {
        self.cx.run_until_parked();

        if !self.with(|window, _| window.is_a11y_active()) {
            VisualTestContext::from_window(self.window.into(), self.cx)
                .simulate_accessibility_activation();
        }

        self.with(TestWindowExt::render_frame);

        let nameless = self.with(|window, _| nameless(window));

        assert!(
            nameless.is_empty(),
            "nobody can tell what this is: {nameless:#?}"
        );
    }

    /// Let one frame pass, for tests that follow a movement.
    pub(super) fn frame(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(16));
        self.settle();
    }

    /// Let a pause or a timer end.
    pub(super) fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.settle();
    }

    pub(super) fn with<R>(&mut self, work: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx
            .update_window(self.window.into(), |_, window, cx| work(window, cx))
            .unwrap()
    }

    /// The view of the window, without keeping it alive.
    pub(super) fn view(&mut self) -> WeakEntity<MainView> {
        self.with(|window, cx| {
            window
                .root::<Root>()
                .flatten()
                .and_then(|root| root.read(cx).view().clone().downcast::<MainView>().ok())
                .unwrap()
                .downgrade()
        })
    }

    /// Change the state as a job or the platform would do it.
    pub(super) fn change(&mut self, change: impl FnOnce(&mut Desktop)) {
        self.cx.update(|cx| shell::act(cx, change));
        self.settle();
    }

    /// Let the running or the next job end without a result.
    pub(super) fn fail(&mut self, stage: FailureStage, reason: &str) {
        self.fail_with(Failure::new(stage, reason));
    }

    pub(super) fn fail_with(&mut self, failure: Failure) {
        self.change(|desktop| {
            desktop.handle(
                DesktopEvent::Job(JobResult::Error {
                    failure,
                    payload: None,
                }),
                Instant::now(),
            );
        });
    }

    pub(super) fn state<R>(&mut self, read: impl FnOnce(&UiState) -> R) -> R {
        let desktop = self.test.entity.clone();

        self.cx.update(|cx| read(&desktop.read(cx).state))
    }

    /// The saved settings, not those of an open draft.
    pub(super) fn config<R>(&mut self, read: impl FnOnce(&AppConfig) -> R) -> R {
        let desktop = self.test.entity.clone();

        self.cx.update(|cx| read(desktop.read(cx).config()))
    }

    pub(super) fn click(&mut self, id: impl Into<ElementId>) {
        self.settle();

        let place = self.find(id).bounds().center();

        self.click_at(place);
    }

    /// A hand never presses and releases in one go. Only assistive technology does.
    pub(super) fn click_at(&mut self, place: Point<Pixels>) {
        self.with(|window, cx| window.pointer_move(place, None, cx));
        self.with(|window, cx| window.pointer_down(place, MouseButton::Left, cx));
        self.with(|window, cx| window.pointer_up(place, MouseButton::Left, cx));
        self.settle();
    }

    /// Press on something and pull it away. Returns whether the pointer took it along.
    pub(super) fn takes_along(&mut self, id: impl Into<ElementId>) -> bool {
        self.settle();

        let place = self.find(id).bounds().center();
        let away = place + point(px(40.), px(0.));

        self.with(|window, cx| window.pointer_move(place, None, cx));
        self.with(|window, cx| window.pointer_down(place, MouseButton::Left, cx));
        self.with(|window, cx| window.pointer_move(away, Some(MouseButton::Left), cx));

        let is_in_hand = self.with(|_, cx| cx.has_active_drag());

        self.with(|window, cx| window.pointer_up(away, MouseButton::Left, cx));
        self.settle();
        is_in_hand
    }

    /// Let the pointer rest on something.
    pub(super) fn point_at(&mut self, id: &'static str) {
        self.with(|window, cx| window.hover(id, cx));
        self.settle();
    }

    /// Take the pointer out of the window.
    pub(super) fn point_elsewhere(&mut self) {
        let exit = MouseExitEvent::default().to_platform_input();

        self.with(|window, cx| window.dispatch_event(exit, cx));
        self.settle();
    }

    /// Click what a screen reader would call by this name.
    pub(super) fn click_label(&mut self, label: &str) {
        let place = self.with(|window, _| window.find_by_label(label).bounds().center());

        self.click_at(place);
    }

    pub(super) fn press(&mut self, key: &str) {
        self.with(|window, cx| window.press(key, cx));
        self.settle();
    }

    /// Type into whatever has the focus.
    pub(super) fn write(&mut self, text: &str) {
        self.with(|window, cx| window.input(text, cx));
        self.settle();
    }

    /// Let an input method compose a text in the focused field, as for Chinese or Japanese.
    pub(super) fn compose(&mut self, text: &str) {
        self.with_input_method(|input, cx| input.compose_text(None, text, None, cx));
        self.settle();
    }

    /// Put this in the place of what was composed.
    pub(super) fn commit(&mut self, text: &str) {
        self.with_input_method(|input, cx| input.commit_text(text, cx));
        self.settle();
    }

    pub(super) fn is_composing(&mut self) -> bool {
        self.with_input_method(|input, cx| input.marked_text_range(cx).is_some())
    }

    /// Replace the text of the focused field.
    pub(super) fn retype(&mut self, text: &str) {
        self.press(SELECT_ALL);
        self.write(text);
    }

    pub(super) fn find(&mut self, id: impl Into<ElementId>) -> ElementSnapshot {
        self.with(|window, _| window.find(id))
    }

    pub(super) fn shows(&mut self, id: impl Into<ElementId>) -> bool {
        self.with(|window, _| window.try_find(id).is_some())
    }

    /// How many messages float over the page.
    pub(super) fn messages(&mut self) -> usize {
        ["status-message", "notice-message"]
            .into_iter()
            .filter(|message| self.shows(*message))
            .count()
    }

    pub(super) fn value(&mut self, id: impl Into<ElementId>) -> String {
        self.find(id).value().unwrap_or_default().to_owned()
    }

    pub(super) fn is_focused(&mut self, id: &'static str) -> bool {
        self.shows(id) && self.find(id).focused() == Some(true)
    }

    /// Whether a button is there and can be pressed.
    pub(super) fn offers(&mut self, id: impl Into<ElementId>) -> bool {
        self.with(|window, _| {
            window
                .try_find(id)
                .is_some_and(|button| button.disabled() != Some(true))
        })
    }

    /// Whether these words could be read or heard in the last frame.
    pub(super) fn says(&mut self, words: &str) -> bool {
        let read = self.painted().iter().any(|text| text == words);

        read || self.with(|window, _| self::words(window).iter().any(|text| text == words))
    }

    /// From now on something reads the window out.
    pub(super) fn simulate_screen_reader(&mut self) {
        VisualTestContext::from_window(self.window.into(), self.cx)
            .simulate_accessibility_activation();
        self.settle();
    }

    /// Whether these words are in the tree that the system was given with the last frame.
    pub(super) fn tells_screen_reader(&mut self, words: &str) -> bool {
        // JSON writes the backslashes in the paths of Windows twice.
        let quoted = serde_json::to_string(words).unwrap();
        let words = &quoted[1..quoted.len() - 1];

        self.with(|window, _| window.debug_a11y_tree_json())
            .is_some_and(|tree| tree.contains(words))
    }

    /// The name that a screen reader says for whatever has the focus.
    pub(super) fn focused_name(&mut self) -> Option<String> {
        self.simulate_screen_reader();

        let tree = self.with(|window, _| window.debug_a11y_tree_json())?;
        let tree = serde_json::from_str::<serde_json::Value>(&tree).ok()?;
        let focus = tree["gpui_focus"].as_str()?;
        let name = tree["nodes"][focus]["aria"]["label"].as_str()?;

        Some(name.to_owned())
    }

    /// Go on with Tab until something has the focus.
    pub(super) fn tab_to(&mut self, id: &'static str) {
        for _ in 0..40 {
            if self.is_focused(id) {
                return;
            }

            self.press("tab");
        }

        panic!("{id} is out of reach");
    }

    /// Names of the elements that hold the focus, from the inside.
    pub(super) fn focused(&mut self) -> Vec<String> {
        self.with(|window, _| {
            window
                .elements()
                .iter()
                .filter(|element| element.focused() == Some(true))
                .filter_map(|element| element.path().last().map(ToString::to_string))
                .collect()
        })
    }

    /// Keys and other texts that the components of the kit painted in the last frame.
    pub(super) fn painted(&mut self) -> Vec<String> {
        self.with(|window, _| {
            texts(window)
                .iter()
                .map(|text| text.text().to_owned())
                .collect()
        })
    }

    /// Let the worker of the history answer, and draw what it found.
    pub(super) fn answer_history(&mut self) {
        let test = &self.test;

        self.cx.update(|cx| test.answer_history(cx));
        self.settle();
    }

    /// What the platform was asked to do since the last call.
    ///
    /// Every visit of the window looks at the desktop, which no test here is about.
    pub(super) fn effects(&mut self) -> Vec<String> {
        let mut effects = self.cx.update(|cx| take_effects(cx));

        effects.retain(|effect| effect != "LookAtDesktop");
        effects
    }

    /// Whether the platform was asked for the displays and the pointer since the last call.
    ///
    /// All other effects are lost.
    pub(super) fn looked_at_desktop(&mut self) -> bool {
        self.cx
            .update(|cx| take_effects(cx))
            .iter()
            .any(|effect| effect == "LookAtDesktop")
    }

    /// Upload what somebody has copied, up to the point where the worker sends it.
    pub(super) fn upload_clipboard(&mut self) {
        self.click("upload-clipboard");
        self.change(|desktop| {
            let file = JobFile {
                name: "clipboard.png".to_owned(),
                size_bytes: 13,
                ..JobFile::default()
            };

            desktop.handle(
                DesktopEvent::Job(JobResult::FileReady { file, saved: None }),
                Instant::now(),
            );
        });
    }

    /// Put a result on the bench whose file exists.
    pub(super) fn show_saved_capture(&mut self) {
        let path = self.test.file("region.png");

        self.change(|desktop| desktop.state.latest = saved_capture(&path));
    }

    /// Put a result on the bench that has a file and a link that works.
    pub(super) fn show_uploaded_capture(&mut self) {
        self.show_saved_capture();
        self.change(|desktop| {
            let latest = &mut desktop.state.latest;

            LINK.clone_into(&mut latest.receipt.link);
            latest.outcome = uploaded();
            desktop.tell(uploaded());
        });
    }

    fn with_input_method<R>(&mut self, work: impl FnOnce(&mut TestInput<'_>, &mut App) -> R) -> R {
        self.with(|window, cx| {
            let input = window.focused_input(cx).unwrap();
            let input = input.as_input().unwrap().clone();
            let handler = ElementInputHandler::new(Bounds::default(), input);

            work(&mut TestInput::new(handler, window), cx)
        })
    }
}

pub(super) const LINK: &str = "https://files.example/region.png";

/// A message as a job sends it when it has finished.
pub(super) fn uploaded() -> Status {
    Status::new(Tone::Success, "Uploaded", "Link ready to copy")
}

/// An upload that is under way.
pub(super) fn uploading() -> Work {
    Work::Uploading(UploadWork {
        progress: 0.4,
        ..UploadWork::default()
    })
}

/// A recording that has just begun and will be uploaded.
pub(super) fn recording() -> Work {
    Work::Recording(RecordingWork {
        started: Instant::now(),
        limit: Duration::from_secs(300),
        size: Some((640, 480)),
        uploads: true,
    })
}

fn window(cx: &mut TestAppContext, test: &TestDesktop) -> WindowHandle<Root> {
    let desktop = test.entity.clone();

    let window = cx.open_window(size(px(1000.), px(680.)), |window, cx| {
        let view = cx.new(|cx| MainView::new(desktop, window, cx));

        Root::new(view, window, cx)
    });

    cx.update(|cx| shell::act(cx, Desktop::window_shown));

    window
}

/// A capture that was saved and not uploaded.
fn saved_capture(path: &Path) -> Latest {
    Latest {
        receipt: Receipt {
            local_path: path.display().to_string(),
            ..Receipt::default()
        },
        outcome: Status::new(Tone::Success, SAVED, ""),
        preview: Preview::Ready(Picture::sample(640, 400)),
        ..Latest::default()
    }
}

/// Windows have no title in tests, and the kit has no name for the others.
///
/// It calls the area of a menu a dialog. Other tests ask for the names of real ones.
/// The words of a tooltip belong to its button already.
const WITHOUT_A_NAME: [&str; 6] = ["Window", "TabList", "Menu", "Dialog", "TextRun", "Tooltip"];

/// Elements that a screen reader finds and cannot name.
fn nameless(window: &Window) -> Vec<String> {
    let tree = window.debug_a11y_tree_json().unwrap_or_default();
    let tree = serde_json::from_str::<serde_json::Value>(&tree).unwrap();

    tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(serde_json::Map::values)
        .filter(|node| {
            let role = node["aria"]["role"].as_str().unwrap_or_default();

            !WITHOUT_A_NAME.contains(&role)
        })
        .filter(|node| {
            let facts = &node["aria"];
            // The name of a label is its value.
            let name = if facts["role"] == "Label" {
                &facts["value"]
            } else {
                &facts["label"]
            };

            name.as_str().is_none_or(str::is_empty)
        })
        .map(ToString::to_string)
        .collect()
}

/// Everything that could be read or heard in the last frame.
pub(super) fn words(window: &Window) -> Vec<SharedString> {
    window
        .elements()
        .iter()
        .flat_map(|element| {
            let path = element.path().iter().map(ToString::to_string);

            [element.label(), element.description(), element.value()]
                .into_iter()
                .flatten()
                .map(ToOwned::to_owned)
                .chain(path)
                .map(SharedString::from)
                .collect::<Vec<_>>()
        })
        .collect()
}
