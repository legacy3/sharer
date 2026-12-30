//! The window on one display. It hands over what happens there, and shows the result.

mod arrangement;
mod composition;

use std::rc::Rc;

use gpui_kit::{
    Action, App, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyBinding, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, Role,
    StatefulInteractiveElement, Styled as _, Subscription, TestSupportExt as _, Window, div, point,
    prelude::FluentBuilder as _,
};

use self::arrangement::Arrangement;
use super::{Decision, Selection, Table, desk::Desk, hint};
use crate::{
    app::native::held_keys,
    ui::{
        theme::{self, TypeRoles as _},
        widgets::crosshair::{DIRECTIONS, LEAP},
    },
};

/// Key context of the overlays.
const CONTEXT: &str = "RegionOverlay";
/// The first frames take longer, because the picture has to reach the graphics card.
///
/// Nothing moves before they are on the screen, or the beginning would be lost.
const STILL_FRAMES: u8 = 2;

/// Move the crosshair by whole pixels.
#[derive(Action, Clone, Debug, PartialEq)]
#[action(namespace = region, no_json)]
struct Step {
    x: i32,
    y: i32,
}

/// Point at the next thing that could be taken, or at the previous one.
#[derive(Action, Clone, Debug, PartialEq)]
#[action(namespace = region, no_json)]
struct Visit {
    is_forward: bool,
}

/// Register the keys that move the crosshair.
///
/// The cursor of the system hides after an action, so that only one crosshair is left.
/// All other keys are read as they are, because some of them are held.
pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    let with_shift = ["shift-left", "shift-right", "shift-up", "shift-down"];

    for ((key, Point { x, y }), key_with_shift) in DIRECTIONS.into_iter().zip(with_shift) {
        let leap = Step {
            x: x * LEAP,
            y: y * LEAP,
        };

        cx.bind_keys([
            KeyBinding::new(key, Step { x, y }, context),
            KeyBinding::new(key_with_shift, leap, context),
        ]);
    }

    cx.bind_keys([
        KeyBinding::new("tab", Visit { is_forward: true }, context),
        KeyBinding::new("shift-tab", Visit { is_forward: false }, context),
    ]);
}

/// The overlay on one display.
pub(crate) struct RegionOverlay {
    table: Rc<Table>,
    desk: Entity<Desk>,
    screen: usize,
    focus: FocusHandle,
    /// How many frames were drawn before the desktop may step back.
    frames: u8,
    arrangement: Arrangement,
    hint: hint::Spot,
    foot: Pixels,
    _subscriptions: [Subscription; 4],
}

impl RegionOverlay {
    pub(crate) fn new(
        selection: Selection,
        screen: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Selection { table, desk, .. } = selection;
        let focus = cx.focus_handle();
        let subscriptions = [
            cx.observe_in(&desk, window, |overlay, _, window, cx| {
                overlay.arrange(window, cx);
            }),
            cx.observe_window_bounds(window, Self::fit),
            cx.observe_window_activation(window, |overlay, window, cx| {
                if window.is_window_active() {
                    let held = held_keys(window);

                    overlay.desk.update(cx, |desk, _| desk.begin_keys(&held));
                }
            }),
            // Some compositors close an overlay on their own, and nothing else would tell that.
            cx.on_release(|overlay, cx| {
                overlay.desk.update(cx, |desk, cx| {
                    if !desk.is_decided() {
                        desk.decide(Decision::Left, cx);
                    }
                });
            }),
        ];

        window.focus(&focus, cx);

        let mut overlay = Self {
            table,
            desk,
            screen,
            focus,
            frames: 0,
            arrangement: Arrangement::default(),
            hint: Rc::default(),
            foot: hint::foot(window, cx),
            _subscriptions: subscriptions,
        };

        overlay
            .desk
            .update(cx, |desk, cx| desk.show(screen, None, cx));
        overlay.fit(window, cx);
        overlay.find_pointer(window, cx);
        overlay
    }

    /// Show another capture, because the compositor put the window on a different display.
    #[cfg_attr(
        not(any(target_os = "linux", all(test, feature = "driver"))),
        expect(dead_code, reason = "only the compositors of Linux do that")
    )]
    pub(crate) fn show_screen(
        &mut self,
        screen: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = std::mem::replace(&mut self.screen, screen);

        self.desk
            .update(cx, |desk, cx| desk.show(screen, Some(before), cx));
        self.fit(window, cx);
    }

    /// Every captured display, in the order that [`Self::show_screen`] counts them.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "only the compositors of Linux need it")
    )]
    pub(crate) fn screens(&self) -> &[sharer::capture::CapturedScreen] {
        &self.table.screens
    }

    /// The window has its size now, or a new one.
    fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (view, scale) = (window.viewport_size(), window.scale_factor());

        self.desk
            .update(cx, |desk, _| desk.fit(self.screen, view, scale));
        self.arrange(window, cx);
    }

    /// Begin where the mouse is already.
    fn find_pointer(&self, window: &Window, cx: &mut Context<Self>) {
        let view = Bounds::new(Point::default(), window.viewport_size());
        let position = window.mouse_position();

        // Wayland reports the pointer itself. Until then the position belongs to
        // another window.
        if cx.compositor_name() != "Wayland" && view.contains(&position) {
            self.desk
                .update(cx, |desk, cx| desk.follow(self.screen, position, cx));
        }
    }

    /// Work out where everything goes, and let it move there.
    fn arrange(&mut self, window: &Window, cx: &mut Context<Self>) {
        let desk = self.desk.read(cx);

        self.arrangement.update(&arrangement::View {
            table: &self.table,
            desk,
            screen: self.screen,
            hint: self.hint.get(),
            lesson: desk.lesson(cx).filter(|_| !self.is_still()),
            tokens: &theme::Palette::tk(&**cx),
            window,
        });
        cx.notify();
    }

    /// Learn when the first frames are on the screen.
    fn count_frame(&self, window: &Window, cx: &mut Context<Self>) {
        if self.is_still() {
            cx.defer_in(window, |overlay, window, cx| {
                overlay.frames += 1;
                overlay.arrange(window, cx);
            });
        }
    }

    const fn is_still(&self) -> bool {
        self.frames < STILL_FRAMES
    }

    fn step(&mut self, step: &Step, _: &mut Window, cx: &mut Context<Self>) {
        let by = point(step.x, step.y);

        self.desk
            .update(cx, |desk, cx| desk.step(self.screen, by, cx));
    }

    fn visit(&mut self, visit: &Visit, _: &mut Window, cx: &mut Context<Self>) {
        self.desk
            .update(cx, |desk, cx| desk.visit(self.screen, visit.is_forward, cx));
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.desk
            .update(cx, |desk, cx| desk.key(self.screen, event, cx));
    }

    fn key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.desk.update(cx, |desk, cx| desk.key_up(event, cx));
    }
}

impl Render for RegionOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.count_frame(window, cx);

        let picture = self.composition(window, cx);
        let desk = self.desk.read(cx);
        let spoken = desk.spoken();
        let lesson = desk.lesson(cx).map(|lesson| lesson.words(desk));
        let overlay = div()
            .id("region-overlay")
            .test_support()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .role(Role::Application)
            // Readers follow the name of what has the focus, so it is also the place for news.
            .aria_label(spoken.unwrap_or_else(|| "Select a region".into()))
            .when_some(lesson, StatefulInteractiveElement::aria_description)
            .on_action(cx.listener(Self::step))
            .on_action(cx.listener(Self::visit))
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(Self::key_up));

        // This window has no root of the kit that would set the type for it.
        let overlay = overlay
            .font_family(theme::SANS)
            .font_features(theme::tabular())
            .t_body()
            .cursor_crosshair();

        overlay
            .size_full()
            .relative()
            .overflow_hidden()
            .children(picture)
    }
}

/// Follow the pointer and the buttons, even beyond the edge of the display.
fn listen(desk: &Entity<Desk>, screen: usize, window: &mut Window) {
    let pressed = desk.clone();

    window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
        if phase.bubble() {
            pressed.update(cx, |desk, cx| match event.button {
                MouseButton::Left => desk.press(screen, event.position, cx),
                // A way out for everybody who has no hand on the keyboard.
                MouseButton::Right => desk.escape(cx),
                _ => {}
            });
        }
    });

    let following = desk.clone();

    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.bubble() {
            following.update(cx, |desk, cx| desk.follow(screen, event.position, cx));
        }
    });

    let released = desk.clone();

    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() && event.button == MouseButton::Left {
            released.update(cx, |desk, cx| desk.release(screen, event.position, cx));
        }
    });

    let left = desk.clone();

    window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
        if phase.bubble() {
            left.update(cx, |desk, cx| desk.leave(screen, cx));
        }
    });
}
