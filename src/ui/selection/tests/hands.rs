//! The overlays under the hand, one headless window for each display.

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    App, AppContext as _, Bounds, DisplayId, ElementId, InputEvent as _, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, Pixels, PlatformInput, Point, Size,
    TestAppContext, VisualTestContext, Window, WindowHandle, point, px, size,
    test::{ElementSnapshot, TestEventExt as _, TestWindowExt},
};
use image::{Rgba, RgbaImage};
use sharer::{capture::CapturedScreen, config::CaptureResolution};

use crate::{
    app::state::SelectionPurpose,
    ui::{
        self,
        lifetime::Promise,
        picture::render_image,
        selection::{Decision, Destination, Goal, RegionOverlay, Selection, aim::Aim},
        theme::Palette as _,
        widgets::paint::rect,
        words::{ENTER, Ending, by_system},
    },
};

const NOTES: &str = "Notes";
const TEAL: &str = "#0B7A75";

/// How a selection ended, with a rectangle of the desktop.
#[derive(Debug, PartialEq)]
enum Outcome {
    Open,
    Left,
    Interrupted,

    Chosen {
        screen: usize,
        position: (i32, i32),
        size: (u32, u32),
    },
}

/// All displays with their overlays.
struct Desk<'a> {
    cx: &'a mut TestAppContext,
    selection: Selection,
    overlays: Vec<WindowHandle<RegionOverlay>>,
    /// The display that the mouse is on. The first one always has the keyboard.
    hand: usize,
}

impl<'a> Desk<'a> {
    /// One display with a window at 320, 240 that is 640 × 240 pixels large.
    fn open(cx: &'a mut TestAppContext) -> Self {
        Self::open_for(cx, goal())
    }

    fn open_for(cx: &'a mut TestAppContext, goal: Goal) -> Self {
        let screen = display((1280, 960), (0, 0)).with_window(NOTES, [0.25, 0.25, 0.5, 0.25]);

        Self::open_on(cx, vec![screen], goal)
    }

    /// A second, smaller display on the right, with a window that fills its left half.
    fn open_on_two(cx: &'a mut TestAppContext) -> Self {
        let screens = vec![
            display((1280, 960), (0, 0)).with_window(NOTES, [0.25, 0.25, 0.5, 0.25]),
            display((1024, 512), (1280, 100)).with_window("Mail", [0., 0., 0.5, 1.]),
        ];

        Self::open_on(cx, screens, goal())
    }

    fn open_on(cx: &'a mut TestAppContext, screens: Vec<CapturedScreen>, goal: Goal) -> Self {
        let count = screens.len();

        Self::open_some(cx, screens, count, goal)
    }

    /// Only the first `count` displays get an overlay, because some desktops have room for one.
    fn open_some(
        cx: &'a mut TestAppContext,
        mut screens: Vec<CapturedScreen>,
        count: usize,
        goal: Goal,
    ) -> Self {
        cx.update(|cx| {
            ui::init(cx);
            // Most tests look at the end of an animation, not at its first frame.
            cx.set_reduce_motion(true);
        });

        let images = screens
            .iter_mut()
            .map(|screen| render_image(screen.take_preview()))
            .collect();
        let selection = cx.update(|cx| Selection::new(screens, images, goal, cx));
        let overlays = (0..count)
            .map(|screen| {
                let selection = selection.clone();
                let (width, height) = selection.screens()[screen].selector_dimensions();
                let extent = size(px(ui::number::float(width)), px(ui::number::float(height)));

                cx.open_window(extent, |window, cx| {
                    RegionOverlay::new(selection, screen, window, cx)
                })
            })
            .collect();
        let mut desk = Self {
            cx,
            selection,
            overlays,
            hand: 0,
        };

        desk.settle();
        desk
    }

    fn settle(&mut self) {
        // The first frames only show the picture, and the instruction is measured in them.
        for _ in 0..4 {
            self.cx.run_until_parked();

            for screen in 0..self.overlays.len() {
                self.on(screen, TestWindowExt::render_frame);
            }
        }
    }

    fn on<R>(&mut self, screen: usize, work: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx
            .update_window(self.overlays[screen].into(), |_, window, cx| {
                work(window, cx)
            })
            .unwrap()
    }

    fn point_at(&mut self, x: i32, y: i32) {
        self.on(self.hand, |window, cx| {
            window.pointer_move(at(x, y), None, cx);
        });
        self.settle();
    }

    fn hold_at(&mut self, x: i32, y: i32) {
        self.on(self.hand, |window, cx| {
            window.pointer_down(at(x, y), MouseButton::Left, cx);
        });
        self.settle();
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        self.on(self.hand, |window, cx| {
            window.pointer_move(at(x, y), Some(MouseButton::Left), cx);
        });
        self.settle();
    }

    fn let_go_at(&mut self, x: i32, y: i32) {
        self.on(self.hand, |window, cx| {
            window.pointer_up(at(x, y), MouseButton::Left, cx);
        });
        self.settle();
    }

    /// The mouse goes to a place where no overlay is.
    fn leave(&mut self) {
        self.on(self.hand, |window, cx| {
            window.dispatch_event(PlatformInput::MouseExited(MouseExitEvent::default()), cx);
        });
        self.settle();
    }

    /// Press a key. It always arrives at the first overlay.
    fn press(&mut self, key: &str) {
        self.on(0, |window, cx| window.press(key, cx));
        self.settle();
    }

    fn hold_key(&mut self, key: &str) {
        self.on(0, |window, cx| window.key_down(key, false, cx));
        self.settle();
    }

    /// The key is still down. Only the X server does not say that this is no new press.
    fn repeat_key(&mut self, key: &str) {
        if cfg!(target_os = "linux") {
            self.hold_key(key);
        }

        self.on(0, |window, cx| window.key_down(key, true, cx));
        self.settle();
    }

    fn let_go_of(&mut self, key: &str) {
        self.on(0, |window, cx| window.key_up(key, cx));
        self.settle();
    }

    /// The overlay gets the keyboard while these keys are down, as `held_keys` tells it.
    fn begin_with(&mut self, keys: &[&str]) {
        self.selection
            .desk
            .update(self.cx, |desk, _| desk.begin_keys(keys));
    }

    /// Another window takes the keyboard for a moment.
    fn lose_the_keyboard(&mut self) {
        VisualTestContext::from_window(self.overlays[0].into(), self.cx).deactivate_window();
        self.on(0, |window, _| window.activate_window());
        self.settle();
    }

    /// Something that can be seen on a display.
    fn find(&mut self, screen: usize, id: impl Into<ElementId>) -> Option<ElementSnapshot> {
        self.on(screen, |window, _| {
            window
                .find_all(id)
                .into_iter()
                .find(ElementSnapshot::visible)
        })
    }

    fn label_of(&mut self, screen: usize, id: &'static str) -> Option<String> {
        let element = self.find(screen, id)?;

        element.value().or(element.label()).map(ToOwned::to_owned)
    }

    /// What the flag under the hand says, for example "640 × 240, Notes".
    fn size_label(&mut self) -> Option<String> {
        self.label_of(self.hand, "region-size")
    }

    fn lesson(&mut self) -> Option<String> {
        self.label_of(self.hand, "region-hint")
    }

    /// What the user has decided since the last call.
    fn outcome(&self) -> Outcome {
        match self.selection.decision.try_recv() {
            Err(_) => Outcome::Open,

            Ok(Decision::Left) => Outcome::Left,

            Ok(Decision::Interrupted) => Outcome::Interrupted,

            Ok(Decision::Chosen { screen, region }) => {
                let region = self.selection.screens()[screen]
                    .desktop_region(region)
                    .unwrap();

                Outcome::Chosen {
                    screen,
                    position: (region.x(), region.y()),
                    size: (region.width(), region.height()),
                }
            }
        }
    }
}

/// A screenshot that stays on this computer.
///
/// With one pixel for each point every system tells the same sizes.
const fn goal() -> Goal {
    Goal {
        purpose: SelectionPurpose::Screenshot,
        resolution: CaptureResolution::Logical,
        destination: Destination::Here,
        stop: Ending::Elsewhere("Stop it in ShareR"),
        farewell: None,
    }
}

fn public_goal() -> Goal {
    Goal {
        destination: Destination::Public {
            host: "Litterbox".into(),
            promise: Promise::After("3 days".to_owned()),
        },
        ..goal()
    }
}

const fn chosen(screen: usize, position: (i32, i32), size: (u32, u32)) -> Outcome {
    Outcome::Chosen {
        screen,
        position,
        size,
    }
}

fn at(x: i32, y: i32) -> Point<Pixels> {
    point(px(ui::number::float(x)), px(ui::number::float(y)))
}

/// A display in one color, at its place on the desktop.
fn display((width, height): (u32, u32), origin: (i32, i32)) -> CapturedScreen {
    CapturedScreen::from_preview(
        RgbaImage::from_pixel(width, height, Rgba([0x0b, 0x7a, 0x75, 0xff])),
        origin,
    )
}

#[gpui_kit::test]
fn the_first_drag_needs_no_click_before_it(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    let overlay = desk.find(0, "region-overlay").unwrap();

    assert_eq!(overlay.focused(), Some(true));

    desk.hold_at(100, 50);
    desk.drag_to(299, 149);
    assert_eq!(desk.size_label().as_deref(), Some("200 × 100"));
    assert_eq!(desk.outcome(), Outcome::Open, "a drag ends with the button");

    desk.let_go_at(299, 149);
    assert_eq!(desk.outcome(), chosen(0, (100, 50), (200, 100)));
}

#[gpui_kit::test]
fn escape_leaves_exactly_once(cx: &mut TestAppContext) {
    let mut desk = Desk::open_on_two(cx);

    desk.press("escape");
    desk.press("escape");
    desk.hold_at(100, 100);
    desk.let_go_at(400, 400);

    assert_eq!(desk.outcome(), Outcome::Left);
    assert_eq!(desk.outcome(), Outcome::Open);
}

#[gpui_kit::test]
fn escape_takes_back_a_drag_before_it_leaves(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.hold_at(100, 50);
    desk.drag_to(300, 150);
    desk.press("escape");
    assert_eq!(
        desk.size_label().as_deref(),
        Some("1280 × 960, Entire display")
    );

    desk.let_go_at(300, 150);
    assert_eq!(desk.outcome(), Outcome::Open, "the drag was taken back");

    desk.press("escape");
    assert_eq!(desk.outcome(), Outcome::Left);
}

#[gpui_kit::test]
fn the_right_button_is_a_way_out_as_well(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.on(0, |window, cx| {
        window.pointer_down(at(400, 300), MouseButton::Right, cx);
        window.pointer_up(at(400, 300), MouseButton::Right, cx);
    });

    assert_eq!(desk.outcome(), Outcome::Left);
}

#[gpui_kit::test]
fn a_click_takes_the_window_under_the_pointer(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.hold_at(500, 300);
    // The hand slips a little.
    desk.let_go_at(501, 301);

    assert_eq!(desk.outcome(), chosen(0, (320, 240), (640, 240)));
}

/// Two pixels further another window may begin, or none.
#[gpui_kit::test]
fn a_click_takes_what_was_marked_when_the_button_went_down(cx: &mut TestAppContext) {
    let notes = ("640 × 240, Notes", chosen(0, (320, 240), (640, 240)));
    let display = ("1280 × 960, Entire display", chosen(0, (0, 0), (1280, 960)));

    for (from, to, (label, outcome)) in [
        ((959, 479), (961, 481), notes),
        ((961, 481), (959, 479), display),
    ] {
        let mut desk = Desk::open(cx);

        desk.hold_at(from.0, from.1);
        desk.drag_to(to.0, to.1);
        assert_eq!(desk.size_label().as_deref(), Some(label), "the mark stays");

        desk.let_go_at(to.0, to.1);
        assert_eq!(desk.outcome(), outcome);
    }
}

#[gpui_kit::test]
fn a_click_beside_all_windows_takes_the_display(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(40, 800);
    assert_eq!(
        desk.size_label().as_deref(),
        Some("1280 × 960, Entire display")
    );

    desk.hold_at(40, 800);
    desk.let_go_at(40, 800);

    assert_eq!(desk.outcome(), chosen(0, (0, 0), (1280, 960)));
}

#[gpui_kit::test]
fn the_outline_stays_while_the_pointer_is_in_the_window(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(330, 250);

    let flag = desk.find(0, "region-size").unwrap();

    assert_eq!(flag.value(), Some("640 × 240, Notes"));

    for (x, y) in [(500, 300), (959, 479), (320, 240), (700, 400)] {
        desk.point_at(x, y);

        let same = desk.find(0, "region-size").unwrap();

        assert_eq!(same.value(), flag.value());
        assert_eq!(same.bounds(), flag.bounds());
    }

    for (x, y) in [(319, 300), (960, 300), (500, 480)] {
        desk.point_at(x, y);
        assert_eq!(
            desk.size_label().as_deref(),
            Some("1280 × 960, Entire display"),
            "{x}, {y} is beside the window"
        );
    }
}

/// A line of text or a separator is thin, and a hand is never perfectly steady.
#[gpui_kit::test]
fn a_thin_drag_never_falls_back_to_the_window(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.hold_at(400, 300);

    for (step, wobble) in (1..).zip([0, 1, 2, 1, 0, -1, 0]) {
        desk.drag_to(400 + step * 30, 300 + wobble);

        let expected = format!("{} × {}", step * 30 + 1, wobble.abs() + 1);

        assert_eq!(desk.size_label(), Some(expected));
    }

    desk.let_go_at(700, 300);
    assert_eq!(desk.outcome(), chosen(0, (400, 300), (301, 1)));
}

#[gpui_kit::test]
fn a_drag_back_to_its_start_takes_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.hold_at(400, 300);
    desk.drag_to(500, 400);
    desk.drag_to(401, 301);
    assert_eq!(desk.size_label().as_deref(), Some("Let go to start over"));

    desk.let_go_at(401, 301);
    assert_eq!(desk.outcome(), Outcome::Open);
    assert_eq!(desk.size_label().as_deref(), Some("640 × 240, Notes"));
}

#[gpui_kit::test]
fn enter_takes_what_is_offered(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(500, 300);
    desk.press("enter");

    assert_eq!(desk.outcome(), chosen(0, (320, 240), (640, 240)));
}

#[gpui_kit::test]
fn a_held_enter_never_takes_what_it_has_just_outlined(cx: &mut TestAppContext) {
    let mut desk = Desk::open_for(cx, public_goal());

    desk.point_at(500, 300);
    desk.leave();
    desk.hold_key("enter");
    desk.repeat_key("enter");
    assert_eq!(desk.outcome(), Outcome::Open);
    assert_eq!(
        desk.size_label().as_deref(),
        Some("1280 × 960, Entire display")
    );

    desk.let_go_of("enter");
    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(0, (0, 0), (1280, 960)));
}

#[gpui_kit::test]
fn a_held_escape_never_leaves_after_it_has_taken_back_a_frame(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.press("space");
    desk.hold_key("escape");
    desk.repeat_key("escape");
    assert_eq!(desk.outcome(), Outcome::Open);

    desk.let_go_of("escape");
    desk.press("escape");
    assert_eq!(desk.outcome(), Outcome::Left);
}

/// It may belong to the shortcut, or to the program that had the keyboard before.
#[gpui_kit::test]
fn a_key_that_was_down_before_the_selection_does_nothing(cx: &mut TestAppContext) {
    let taken = chosen(0, (320, 240), (640, 240));

    for (key, outcome) in [("enter", taken), ("escape", Outcome::Left)] {
        let mut desk = Desk::open(cx);

        desk.point_at(500, 300);
        desk.begin_with(&["enter", "escape"]);
        desk.repeat_key("enter");
        desk.repeat_key("escape");
        assert_eq!(desk.outcome(), Outcome::Open, "{key}");

        desk.let_go_of(key);
        desk.press(key);
        assert_eq!(desk.outcome(), outcome, "{key}");
    }
}

/// Another key that goes down or up says nothing about the first one.
#[gpui_kit::test]
fn a_held_enter_takes_nothing_after_another_key_was_used(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(500, 300);
    desk.begin_with(&["enter"]);
    desk.press("c");
    desk.repeat_key("enter");
    assert_eq!(desk.outcome(), Outcome::Open);

    desk.let_go_of("enter");
    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(0, (320, 240), (640, 240)));
}

/// The next press of the same key is a new one, or it would do nothing without a word.
#[gpui_kit::test]
fn a_key_counts_again_after_its_release_got_lost(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(500, 300);
    desk.press("space");
    desk.hold_key("escape");
    desk.lose_the_keyboard();
    desk.hold_key("escape");
    assert_eq!(desk.outcome(), Outcome::Left);
}

/// macOS never tells that a key was released that went down together with Command.
#[cfg(not(target_os = "linux"))]
#[gpui_kit::test]
fn a_color_can_be_copied_twice_without_a_release_between(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(500, 300);

    for _ in 0..2 {
        desk.cx
            .write_to_clipboard(gpui_kit::ClipboardItem::new_string("other".to_owned()));
        desk.hold_key("cmd-c");

        let copied = desk.cx.read_from_clipboard().and_then(|item| item.text());

        assert_eq!(copied.as_deref(), Some(TEAL));
    }
}

#[gpui_kit::test]
fn arrow_keys_place_single_pixels(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(100, 100);
    desk.press("right");
    desk.press("shift-down");
    desk.hold_at(100, 100);
    desk.drag_to(200, 200);
    desk.press("shift-right");
    desk.press("up");
    assert_eq!(desk.size_label().as_deref(), Some("110 × 90"));

    desk.let_go_at(200, 200);
    assert_eq!(desk.outcome(), chosen(0, (101, 110), (110, 90)));
}

#[gpui_kit::test]
fn the_keyboard_alone_can_draw_a_frame(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(500, 300);
    desk.press("left");
    assert_eq!(
        desk.label_of(0, "region-overlay").as_deref(),
        Some("499, 300, Notes, 640 × 240")
    );
    assert!(desk.lesson().unwrap().starts_with("Space sets a corner"));

    desk.press("space");
    assert_eq!(desk.size_label().as_deref(), Some("1 × 1"));
    desk.press("enter");
    assert_eq!(desk.outcome(), Outcome::Open, "that is only a beginning");

    for _ in 0..4 {
        desk.press("shift-right");
    }

    desk.press("down");
    assert_eq!(desk.size_label().as_deref(), Some("41 × 2"));
    assert_eq!(
        desk.label_of(0, "region-overlay").as_deref(),
        Some("41 × 2, corner at 539, 301")
    );
    assert!(desk.lesson().unwrap().starts_with("Arrow keys draw"));

    // While Space is held, the same keys move the frame.
    desk.hold_key("space");
    desk.press("shift-down");
    desk.let_go_of("space");
    assert_eq!(desk.size_label().as_deref(), Some("41 × 2"));

    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(0, (499, 310), (41, 2)));
}

#[gpui_kit::test]
fn escape_takes_back_a_corner_that_a_key_has_set(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(500, 300);
    desk.press("space");
    desk.press("right");
    desk.press("escape");
    assert_eq!(desk.size_label().as_deref(), Some("640 × 240, Notes"));
    assert_eq!(desk.outcome(), Outcome::Open);

    desk.press("escape");
    assert_eq!(desk.outcome(), Outcome::Left);
}

#[gpui_kit::test]
fn tab_visits_everything_that_can_be_taken(cx: &mut TestAppContext) {
    fn focus(desk: &mut Desk<'_>) -> Option<String> {
        desk.label_of(0, "region-overlay")
    }

    let mut desk = Desk::open_on_two(cx);

    desk.point_at(40, 40);

    let mut seen = Vec::new();

    for _ in 0..4 {
        desk.press("tab");
        seen.push(focus(&mut desk).unwrap());
    }

    let names = ["Mail", "Entire display", "Notes", "Entire display"];

    for (place, name) in seen.iter().zip(names) {
        assert!(place.contains(name), "{seen:?}");
    }

    desk.press("shift-tab");
    desk.press("shift-tab");
    desk.press("shift-tab");
    assert_eq!(focus(&mut desk).as_ref(), seen.first());

    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(1, (1280, 100), (512, 512)));
}

/// GNOME under Wayland has room for one overlay, and nobody sees what is marked elsewhere.
#[gpui_kit::test]
fn the_keys_stay_on_displays_with_an_overlay(cx: &mut TestAppContext) {
    let screens = vec![
        display((1280, 960), (0, 0)),
        display((1024, 512), (1280, 100)).with_window("Mail", [0., 0., 0.5, 1.]),
    ];
    let mut desk = Desk::open_some(cx, screens, 1, goal());

    desk.point_at(40, 40);

    for key in ["tab", "tab", "shift-tab", "right"] {
        desk.press(key);
        assert_eq!(
            desk.size_label().as_deref(),
            Some("1280 × 960, Entire display"),
            "{key}"
        );
    }

    // Neither the other display nor its window is promised.
    assert_eq!(
        desk.lesson(),
        Some(format!(
            "Space sets a corner. {ENTER} selects the outlined area. Escape cancels"
        ))
    );

    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(0, (0, 0), (1280, 960)));
}

/// The mouse still lies on the first display while the keys are at work on the second one.
#[gpui_kit::test]
fn a_tremor_of_the_hand_does_not_disturb_the_keys(cx: &mut TestAppContext) {
    fn place(desk: &mut Desk<'_>) -> String {
        desk.label_of(0, "region-overlay").unwrap()
    }

    let mut desk = Desk::open_on_two(cx);

    desk.point_at(40, 40);
    desk.press("tab");
    assert!(place(&mut desk).contains("Mail"));

    desk.point_at(41, 40);
    desk.point_at(42, 41);
    assert!(place(&mut desk).contains("Mail"));

    // The keys come back to the display of the mouse, which has not moved since.
    desk.press("tab");
    desk.press("tab");
    assert!(place(&mut desk).contains("Notes"));

    desk.point_at(41, 41);
    assert!(place(&mut desk).contains("Notes"));

    // Many short steps are a movement in the end.
    desk.press("shift-tab");
    desk.press("shift-tab");
    assert!(place(&mut desk).contains("Mail"));

    for x in 42..50 {
        desk.point_at(x, 41);
    }

    assert_eq!(
        desk.size_label().as_deref(),
        Some("1280 × 960, Entire display")
    );
}

#[gpui_kit::test]
fn space_carries_the_frame(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.hold_at(100, 100);
    desk.drag_to(199, 149);
    desk.hold_key("space");
    desk.drag_to(229, 159);
    assert_eq!(desk.size_label().as_deref(), Some("100 × 50"));

    desk.let_go_of("space");
    desk.drag_to(249, 179);
    desk.let_go_at(249, 179);

    assert_eq!(desk.outcome(), chosen(0, (130, 110), (120, 70)));
}

#[gpui_kit::test]
fn the_instruction_leaves_after_the_first_drag(cx: &mut TestAppContext) {
    const WORDS: &str = "Drag a region, or click a window or display. \
                         Arrow keys move the crosshair. Escape cancels";

    let mut desk = Desk::open_on_two(cx);

    desk.point_at(500, 300);
    assert_eq!(desk.lesson().as_deref(), Some(WORDS));
    assert_eq!(desk.label_of(1, "region-hint").as_deref(), Some(WORDS));

    // The same sentence stays for the whole display, so that nothing has to be read twice.
    desk.point_at(100, 100);
    assert_eq!(desk.lesson().as_deref(), Some(WORDS));

    // It also makes room for the pointer.
    let hint = desk.find(0, "region-hint").unwrap().bounds();

    desk.on(0, |window, cx| {
        window.pointer_move(hint.center(), None, cx);
    });
    desk.settle();
    assert_eq!(desk.lesson(), None);

    desk.point_at(100, 100);
    assert!(desk.lesson().is_some());

    // Whoever drags for the first time learns what else is possible.
    desk.hold_at(100, 100);
    desk.drag_to(200, 200);
    assert_eq!(
        desk.lesson().as_deref(),
        Some("Space moves the selection. Escape starts over")
    );

    desk.press("escape");
    desk.point_at(100, 100);
    assert_eq!(desk.lesson(), None);
    assert_eq!(desk.label_of(1, "region-hint"), None);
}

/// Some systems do not tell where their windows are.
#[gpui_kit::test]
fn nobody_is_sent_to_windows_that_cannot_be_taken(cx: &mut TestAppContext) {
    const ELSEWHERE: (i32, i32) = (1280, 100);

    for (places, next) in [
        (vec![(0, 0)], ""),
        (vec![(0, 0), ELSEWHERE], "Tab outlines the next display. "),
    ] {
        let screens = places
            .into_iter()
            .map(|place| display((1280, 960), place))
            .collect();
        let mut desk = Desk::open_on(cx, screens, goal());

        desk.point_at(500, 300);
        assert_eq!(
            desk.lesson().as_deref(),
            Some(
                "Drag a region, or click for the whole display. Arrow keys move the crosshair. \
             Escape cancels"
            )
        );

        desk.press("left");
        assert_eq!(
            desk.lesson().unwrap(),
            format!("Space sets a corner. {next}{ENTER} selects the outlined area. Escape cancels")
        );
    }
}

/// Whoever has finished a drag once does not need to learn it again.
#[gpui_kit::test]
fn a_lesson_is_only_given_until_it_is_learned(cx: &mut TestAppContext) {
    let mut lessons = Vec::new();

    for _ in 0..2 {
        let mut desk = Desk::open(cx);

        desk.hold_at(100, 100);
        desk.drag_to(200, 200);
        lessons.push(desk.lesson().is_some());
        desk.let_go_at(200, 200);
    }

    assert_eq!(lessons, [true, false]);
}

#[gpui_kit::test]
fn a_public_capture_says_so_before_it_is_taken(cx: &mut TestAppContext) {
    let mut desk = Desk::open_for(cx, public_goal());

    desk.point_at(500, 300);
    assert_eq!(
        desk.lesson().as_deref(),
        Some(
            "Drag a region, or click a window or display. \
             Public on Litterbox, 3 days. Arrow keys move the crosshair. Escape cancels"
        )
    );

    desk.hold_at(100, 100);
    desk.drag_to(299, 199);
    assert_eq!(
        desk.size_label().as_deref(),
        Some("200 × 100, Public on Litterbox")
    );
}

#[gpui_kit::test]
fn a_recording_says_how_it_ends(cx: &mut TestAppContext) {
    let mut desk = Desk::open_for(
        cx,
        Goal {
            purpose: SelectionPurpose::Recording,
            stop: Ending::Keys("Ctrl+Shift+Print".into()),
            ..goal()
        },
    );

    desk.point_at(500, 300);
    assert_eq!(
        desk.lesson().as_deref(),
        Some(
            "Drag a region to record, or click a window or display. \
             Ctrl+Shift+Print stops the recording. Arrow keys move the crosshair. \
             Escape cancels"
        )
    );

    desk.hold_at(100, 100);
    desk.let_go_at(299, 199);
    assert_eq!(desk.outcome(), chosen(0, (100, 100), (200, 100)));
}

/// Only macOS selects in points. Here each of them is two pixels wide and high.
#[gpui_kit::test]
fn a_size_is_that_of_the_file(cx: &mut TestAppContext) {
    let mut desk = Desk::open_for(
        cx,
        Goal {
            resolution: CaptureResolution::Native,
            ..goal()
        },
    );

    desk.hold_at(100, 100);
    desk.drag_to(299, 199);
    assert_eq!(
        desk.size_label().as_deref(),
        Some(by_system("400 × 200", "200 × 100"))
    );
}

/// Nothing that `ShareR` shows afterwards would stay out of such a recording.
#[gpui_kit::test]
fn the_overlay_says_that_all_of_the_display_is_recorded(cx: &mut TestAppContext) {
    const FAREWELL: &str = "Recording. Ctrl+Shift+PrtSc stops it.";

    let goal = |purpose| Goal {
        purpose,
        farewell: Some(FAREWELL.into()),
        ..goal()
    };
    let mut said = |purpose, screens: Vec<CapturedScreen>, end: (i32, i32)| {
        let mut desk = Desk::open_on(cx, screens, goal(purpose));

        desk.hold_at(10, 10);
        desk.let_go_at(end.0, end.1);
        assert!(!matches!(desk.outcome(), Outcome::Open));

        desk.label_of(0, "region-overlay")
    };
    let one = || vec![display((1280, 720), (0, 0))];
    let two = || {
        vec![
            display((1280, 720), (0, 0)),
            display((1280, 720), (1280, 0)),
        ]
    };

    assert_eq!(
        said(SelectionPurpose::Recording, one(), (10, 10)).as_deref(),
        Some(FAREWELL)
    );

    for (purpose, screens, end) in [
        (SelectionPurpose::Screenshot, one(), (10, 10)),
        (SelectionPurpose::Recording, two(), (10, 10)),
        (SelectionPurpose::Recording, one(), (200, 200)),
    ] {
        assert_ne!(said(purpose, screens, end).as_deref(), Some(FAREWELL));
    }
}

#[gpui_kit::test]
fn a_region_that_is_too_large_to_record_waits_until_it_is_smaller(cx: &mut TestAppContext) {
    const REASON: &str =
        "Too large to record. At most 3840 × 2160, or another shape with 8.3 million pixels";

    let recording = || Goal {
        purpose: SelectionPurpose::Recording,
        ..goal()
    };
    let screens = || vec![display((3840, 2400), (0, 0)).with_window(NOTES, [0., 0., 0.5, 0.5])];
    let mut desk = Desk::open_on(cx, screens(), recording());

    // Neither a click on the display nor its keys end the selection.
    desk.point_at(3000, 2000);
    assert_eq!(
        desk.size_label(),
        Some(format!("3840 × 2400. {REASON}")),
        "the name of the display matters less"
    );
    desk.hold_at(3000, 2000);
    desk.let_go_at(3000, 2000);
    desk.press("enter");
    assert_eq!(desk.outcome(), Outcome::Open);

    // The frame stays in the hand after the button is up.
    desk.hold_at(0, 0);
    desk.drag_to(3839, 2399);
    desk.let_go_at(3839, 2399);
    assert_eq!(desk.outcome(), Outcome::Open);
    assert_eq!(desk.size_label(), Some(format!("3840 × 2400. {REASON}")));
    desk.point_at(3839, 2159);
    assert_eq!(desk.size_label().as_deref(), Some("3840 × 2160"));
    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(0, (0, 0), (3840, 2160)));

    // A second click takes it as well, and the keys tell the reason to screen readers.
    let mut desk = Desk::open_on(desk.cx, screens(), recording());

    desk.hold_at(0, 0);
    desk.let_go_at(3839, 2399);
    desk.press("left");
    assert_eq!(
        desk.label_of(0, "region-overlay"),
        Some(format!("3839 × 2400, corner at 3838, 2399. {REASON}"))
    );
    desk.hold_at(1919, 1199);
    desk.let_go_at(1919, 1199);
    assert_eq!(desk.outcome(), chosen(0, (0, 0), (1920, 1200)));

    // A window that is small enough can be clicked, and a screenshot has no limit.
    let mut desk = Desk::open_on(desk.cx, screens(), recording());

    desk.hold_at(500, 500);
    desk.let_go_at(500, 500);
    assert_eq!(desk.outcome(), chosen(0, (0, 0), (1920, 1200)));
    let mut desk = Desk::open_on(desk.cx, screens(), goal());

    desk.hold_at(3000, 2000);
    desk.let_go_at(3000, 2000);
    assert_eq!(desk.outcome(), chosen(0, (0, 0), (3840, 2400)));
}

#[gpui_kit::test]
fn the_hand_is_on_one_display_at_a_time(cx: &mut TestAppContext) {
    let mut desk = Desk::open_on_two(cx);

    desk.point_at(500, 300);
    assert!(desk.find(0, "region-loupe").is_some());

    desk.hand = 1;
    desk.point_at(100, 100);
    assert!(desk.find(0, "region-loupe").is_none());
    assert!(desk.find(0, "region-size").is_none());
    assert!(desk.find(1, "region-loupe").is_some());

    // The first overlay still has the keyboard.
    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(1, (1280, 100), (512, 512)));
}

/// The overlays fade away after the decision, and a quick hand is still above them.
#[gpui_kit::test]
fn nothing_changes_after_the_decision(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.hold_at(100, 100);
    desk.let_go_at(299, 199);

    desk.hold_at(500, 500);
    desk.drag_to(700, 700);
    desk.let_go_at(700, 700);
    desk.press("right");
    desk.press("enter");
    desk.press("escape");

    let frame = desk.cx.update(|cx| {
        let desk = desk.selection.desk.read(cx);

        desk.aim_on(0).and_then(Aim::frame)
    });

    assert_eq!(frame.map(|frame| frame.size), Some(size(200, 100)));
    assert_eq!(desk.outcome(), chosen(0, (100, 100), (200, 100)));
    assert_eq!(desk.outcome(), Outcome::Open, "there is no second decision");
}

/// A frame belongs to the display on which it began, wherever the hand goes.
#[gpui_kit::test]
fn a_frame_stays_on_its_display(cx: &mut TestAppContext) {
    let mut desk = Desk::open_on_two(cx);

    desk.hold_at(100, 100);
    desk.drag_to(299, 199);

    desk.hand = 1;
    desk.drag_to(50, 50);
    desk.let_go_at(50, 50);
    assert_eq!(desk.outcome(), Outcome::Open);

    desk.hand = 0;
    assert_eq!(desk.size_label().as_deref(), Some("200 × 100"));

    desk.let_go_at(299, 199);
    assert_eq!(desk.outcome(), chosen(0, (100, 100), (200, 100)));
}

/// Between two displays, or on one without an overlay, the hand offers nothing.
#[gpui_kit::test]
fn nothing_is_offered_where_no_hand_is(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(330, 250);
    assert_eq!(desk.size_label().as_deref(), Some("640 × 240, Notes"));

    desk.leave();
    assert_eq!(desk.size_label(), None);
    assert!(desk.find(0, "region-loupe").is_none());

    // The keys go on without the hand.
    desk.press("tab");
    desk.leave();
    assert_eq!(desk.size_label().as_deref(), Some("640 × 240, Notes"));

    desk.hold_at(100, 100);
    desk.drag_to(299, 199);
    desk.leave();
    assert_eq!(desk.size_label().as_deref(), Some("200 × 100"));
}

/// The pictures of the displays are only true as long as these stay where they are.
#[gpui_kit::test]
fn a_new_display_interrupts_the_selection(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    let known = desk.cx.update(|cx| cx.displays().remove(0).id());

    desk.cx
        .simulate_display_refresh_interval_change(known, Some(Duration::from_millis(8)));
    desk.settle();
    assert_eq!(desk.outcome(), Outcome::Open, "no display has moved");

    desk.cx
        .simulate_display_added(DisplayId::new(u64::from(known) + 1), None);
    desk.settle();
    assert_eq!(desk.outcome(), Outcome::Interrupted);
}

/// Some compositors close an overlay without asking, for example with Alt+F4.
#[gpui_kit::test]
fn an_overlay_that_goes_away_by_itself_ends_the_selection(cx: &mut TestAppContext) {
    for (count, gone) in [(1, 0), (2, 0), (2, 1)] {
        let mut desk = if count == 1 {
            Desk::open(cx)
        } else {
            Desk::open_on_two(cx)
        };

        desk.on(gone, |window, _| window.remove_window());
        desk.cx.run_until_parked();
        assert_eq!(desk.outcome(), Outcome::Left, "{gone} of {count}");

        // The others follow, and nobody decides twice.
        for overlay in desk.overlays {
            let _ = overlay.update(desk.cx, |_, window, _| window.remove_window());
        }

        desk.cx.run_until_parked();
        assert!(desk.selection.decision.try_recv().is_err());
    }
}

#[gpui_kit::test]
fn overlays_that_close_after_the_choice_do_not_take_it_back(cx: &mut TestAppContext) {
    let mut desk = Desk::open_on_two(cx);

    desk.point_at(400, 300);
    desk.press("enter");
    assert_eq!(desk.outcome(), chosen(0, (320, 240), (640, 240)));

    for overlay in desk.overlays {
        overlay
            .update(desk.cx, |_, window, _| window.remove_window())
            .unwrap();
    }

    desk.cx.run_until_parked();
    assert!(desk.selection.decision.try_recv().is_err());
}

/// The color of a frame says where the capture goes, before a single word is read.
#[gpui_kit::test]
fn a_public_frame_has_the_color_of_the_public(cx: &mut TestAppContext) {
    let t = cx.update(|cx| {
        ui::init(cx);
        cx.tk()
    });

    assert_eq!(goal().fill(&t), t.local_fill);
    assert_eq!(public_goal().fill(&t), t.public_fill);
    assert_ne!(t.local_fill, t.public_fill);
}

/// Every key arrives at the first overlay, but it means the display under the hand.
#[gpui_kit::test]
fn all_keys_work_on_a_display_that_has_no_keyboard(cx: &mut TestAppContext) {
    let mut desk = Desk::open_on_two(cx);

    desk.hand = 1;
    desk.point_at(700, 200);

    for key in ["left", "up", "shift-right", "shift-down", "c", "tab"] {
        desk.press(key);
        assert_eq!(desk.outcome(), Outcome::Open, "{key}");
    }

    // Only a real movement takes the crosshair back.
    desk.point_at(700, 210);
    desk.press("space");
    desk.press("shift-right");
    desk.press("shift-down");
    assert_eq!(desk.size_label().as_deref(), Some("11 × 11"));
    desk.press("escape");
    assert_eq!(desk.outcome(), Outcome::Open);

    desk.hold_at(600, 100);
    desk.drag_to(699, 149);
    desk.press("right");
    desk.hold_key("space");
    desk.drag_to(719, 159);
    desk.let_go_of("space");
    desk.press("enter");

    // Twenty pixels to the right, ten down, and one wider.
    assert_eq!(desk.outcome(), chosen(1, (1900, 210), (101, 50)));
}

#[gpui_kit::test]
fn a_frame_on_the_second_display_has_its_own_pixels(cx: &mut TestAppContext) {
    let mut desk = Desk::open_on_two(cx);

    // This window shows two pixels of the display in each unit.
    desk.cx
        .simulate_window_resize(desk.overlays[1].into(), size(px(512.), px(256.)));
    desk.on(1, |window, cx| {
        window.pointer_down(at(300, 100), MouseButton::Left, cx);
        window.pointer_move(at(350, 150), Some(MouseButton::Left), cx);
        window.pointer_up(at(350, 150), MouseButton::Left, cx);
    });

    assert_eq!(desk.outcome(), chosen(1, (1880, 300), (101, 101)));
}

#[gpui_kit::test]
fn the_color_under_the_pointer_can_be_copied(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(500, 300);
    desk.press("c");

    let copied = desk.cx.read_from_clipboard().and_then(|item| item.text());

    assert_eq!(copied.as_deref(), Some(TEAL));
    assert_eq!(
        desk.label_of(0, "region-overlay"),
        Some(format!("{TEAL} copied"))
    );
    assert_eq!(desk.outcome(), Outcome::Open);
}

/// Nobody has to find the instruction, which lies far away from the crosshair.
#[gpui_kit::test]
fn the_overlay_says_what_the_keys_do(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);
    let overlay = desk.find(0, "region-overlay").unwrap();

    assert_eq!(overlay.label(), Some("Select a region"));
    assert_eq!(
        overlay.description(),
        Some(
            "Drag a region, or click a window or display. Arrow keys move the crosshair. \
             Escape cancels"
        )
    );

    desk.press("left");

    let overlay = desk.find(0, "region-overlay").unwrap();
    let keys = overlay.description().unwrap();

    assert!(keys.starts_with("Space sets a corner"), "{keys}");
}

/// A pixel beside the crosshair may have another color.
#[gpui_kit::test]
fn the_copied_color_belongs_to_one_pixel(cx: &mut TestAppContext) {
    let mut picture = RgbaImage::from_pixel(1280, 960, Rgba([0x0b, 0x7a, 0x75, 0xff]));

    picture.put_pixel(500, 300, Rgba([0xc0, 0xff, 0xee, 0xff]));

    let screen = CapturedScreen::from_preview(picture, (0, 0));
    let mut desk = Desk::open_on(cx, vec![screen], goal());

    for (x, color) in [(499, TEAL), (500, "#C0FFEE"), (501, TEAL)] {
        desk.point_at(x, 300);
        desk.press("c");

        let copied = desk.cx.read_from_clipboard().and_then(|item| item.text());

        assert_eq!(copied.as_deref(), Some(color), "at {x}");
    }
}

#[gpui_kit::test]
fn the_compositor_may_choose_another_display(cx: &mut TestAppContext) {
    let mut desk = Desk::open_on_two(cx);
    let overlay = desk.overlays[0];

    overlay
        .update(desk.cx, |overlay, window, cx| {
            overlay.show_screen(1, window, cx);
        })
        .unwrap();
    desk.point_at(100, 100);

    assert_eq!(desk.size_label().as_deref(), Some("512 × 512, Mail"));
}

/// The compositor answers a moment later, and quick keys were on the first display already.
#[gpui_kit::test]
fn nothing_can_be_taken_on_a_display_that_the_overlay_has_left(cx: &mut TestAppContext) {
    let screens = || {
        vec![
            display((1280, 960), (0, 0)).with_window(NOTES, [0.25, 0.25, 0.5, 0.25]),
            display((1024, 512), (1280, 100)).with_window("Mail", [0., 0., 0.5, 1.]),
        ]
    };

    // An outlined window, and a frame that has begun.
    for key in ["tab", "space"] {
        let mut desk = Desk::open_some(cx, screens(), 1, goal());

        desk.point_at(500, 300);
        desk.press(key);
        desk.overlays[0]
            .update(desk.cx, |overlay, window, cx| {
                overlay.show_screen(1, window, cx);
            })
            .unwrap();
        desk.settle();
        assert_eq!(desk.size_label(), None, "{key}");

        // The first press only outlines what the second one takes.
        desk.press("enter");
        assert_eq!(desk.outcome(), Outcome::Open, "{key}");
        assert_eq!(
            desk.size_label().as_deref(),
            Some("1024 × 512, Entire display")
        );

        desk.press("tab");
        assert_eq!(desk.size_label().as_deref(), Some("512 × 512, Mail"));
        desk.press("enter");
        assert_eq!(desk.outcome(), chosen(1, (1280, 100), (512, 512)));
    }
}

/// The last frame of the first display is still on the screen when the mouse goes on.
#[gpui_kit::test]
fn the_mouse_never_leads_back_to_a_display_that_the_overlay_has_left(cx: &mut TestAppContext) {
    let position = at(130, 110);
    let late = [
        MouseMoveEvent {
            position,
            ..MouseMoveEvent::default()
        }
        .to_platform_input(),
        MouseDownEvent {
            position,
            ..MouseDownEvent::default()
        }
        .to_platform_input(),
    ];

    for event in late {
        let screens = vec![
            display((1280, 960), (0, 0)),
            display((1024, 512), (1280, 0)),
        ];
        let mut desk = Desk::open_some(cx, screens, 1, public_goal());

        desk.point_at(100, 100);
        desk.overlays[0]
            .update(desk.cx, |overlay, window, cx| {
                overlay.show_screen(1, window, cx);
                window.dispatch_event(event, cx);
            })
            .unwrap();
        desk.settle();
        assert_eq!(desk.size_label(), None);

        desk.press("enter");
        assert_eq!(desk.outcome(), Outcome::Open);
        desk.press("enter");
        assert_eq!(desk.outcome(), chosen(1, (1280, 0), (1024, 512)));
    }
}

/// The window was on the second display from the beginning, and the mouse in it as well.
#[gpui_kit::test]
fn the_hand_rests_when_its_overlay_shows_another_display(cx: &mut TestAppContext) {
    let screens = vec![
        display((1280, 960), (0, 0)),
        display((1024, 512), (1280, 0)).with_window("Mail", [0., 0., 0.5, 1.]),
    ];
    let mut desk = Desk::open_some(cx, screens, 1, goal());

    desk.point_at(700, 300);
    desk.overlays[0]
        .update(desk.cx, |overlay, window, cx| {
            overlay.show_screen(1, window, cx);
        })
        .unwrap();
    desk.press("tab");
    assert_eq!(desk.size_label().as_deref(), Some("512 × 512, Mail"));

    desk.point_at(701, 300);
    assert_eq!(
        desk.size_label().as_deref(),
        Some("512 × 512, Mail"),
        "a tremor"
    );
}

/// A frame may reach the edges of the display on any of its sides.
#[gpui_kit::test]
fn the_size_stays_off_a_frame_that_reaches_the_edges(cx: &mut TestAppContext) {
    // They may touch an edge, which does not count as inside.
    let display = rect(px(0.), px(0.), px(1280.), px(960.)).dilate(px(0.1));
    let mut desk = Desk::open_for(cx, public_goal());

    for (from, to) in [
        ((400, 0), (800, 959)),
        ((800, 959), (400, 0)),
        ((0, 0), (700, 959)),
        ((0, 300), (1279, 600)),
        ((1279, 0), (600, 959)),
        ((0, 0), (1279, 500)),
        ((0, 959), (1279, 500)),
        ((0, 0), (300, 300)),
        ((1279, 959), (900, 900)),
    ] {
        desk.hold_at(from.0, from.1);
        desk.drag_to(to.0, to.1);

        let frame = Bounds::from_corners(
            at(from.0.min(to.0), from.1.min(to.1)),
            at(from.0.max(to.0) + 1, from.1.max(to.1) + 1),
        );

        for id in ["region-size", "region-loupe"] {
            let place = desk.find(0, id).unwrap().bounds();

            assert!(!place.intersects(&frame), "{id} {place:?} on {frame:?}");
            assert!(place.is_contained_within(&display), "{id} {place:?}");
        }

        desk.press("escape");
        desk.let_go_at(to.0, to.1);
    }
}

/// Wherever the hand is, the plates stand beside each other and outside of the frame.
#[gpui_kit::test]
fn the_plates_never_lie_on_each_other(cx: &mut TestAppContext) {
    fn places(desk: &mut Desk<'_>) -> Vec<Bounds<Pixels>> {
        ["region-size", "region-loupe", "region-hint"]
            .into_iter()
            .filter_map(|id| desk.find(0, id))
            .map(|plate| plate.bounds())
            .collect()
    }

    let mut desk = Desk::open(cx);

    for x in (0..1280).step_by(151).chain([1279]) {
        for y in (0..960).step_by(113).chain([959]) {
            desk.point_at(x, y);

            let places = places(&mut desk);

            for (index, place) in places.iter().enumerate() {
                for other in &places[index + 1..] {
                    assert!(!place.intersects(other), "{places:?} at {x}, {y}");
                }
            }
        }
    }

    desk.hold_at(300, 300);

    // In a corner of the display there is no room beside the pointer.
    for (x, y) in [
        (302, 302),
        (700, 500),
        (1279, 959),
        (0, 0),
        (0, 959),
        (900, 10),
    ] {
        desk.drag_to(x, y);

        let frame = Bounds::from_corners(
            at(x.min(300), y.min(300)),
            at(x.max(300) + 1, y.max(300) + 1),
        );

        for place in places(&mut desk) {
            assert!(!place.intersects(&frame), "{place:?} hides {frame:?}");
        }
    }
}

/// A slow hand passes many places, and the plates remember where they were before.
#[gpui_kit::test]
fn a_wandering_hand_never_ends_below_a_plate(cx: &mut TestAppContext) {
    // Always the same way, but one that nobody has thought of.
    let mut seed = 7_i32;
    let mut random = |limit: i32| {
        seed = (seed * 1103 + 12_345) % 65_536;
        seed * limit / 65_536
    };

    for (screen, width, height) in [
        (display((1280, 960), (0, 0)), 1280, 960),
        (display((1720, 520), (0, 0)), 1720, 520),
        (display((800, 600), (0, 0)), 800, 600),
        (display((500, 900), (0, 0)), 500, 900),
    ] {
        let mut desk = Desk::open_on(cx, vec![screen], public_goal());

        for _ in 0..20 {
            let start = (random(width), random(height));
            let mut hand = start;

            desk.point_at(hand.0, hand.1);
            desk.on(0, |window, cx| {
                window.pointer_down(at(hand.0, hand.1), MouseButton::Left, cx);
            });

            for _ in 0..3 {
                // Hands like to go beyond the edges.
                let far = |length: i32, place: i32| (place * 2 - length / 2).clamp(0, length - 1);
                let to = (far(width, random(width)), far(height, random(height)));

                for step in 1..=12 {
                    let along = |from: i32, to: i32| from + (to - from) * step / 12;
                    let (x, y) = (along(hand.0, to.0), along(hand.1, to.1));

                    desk.on(0, |window, cx| {
                        window.pointer_move(at(x, y), Some(MouseButton::Left), cx);
                    });
                    desk.cx.run_until_parked();
                    desk.on(0, TestWindowExt::render_frame);

                    let frame = Bounds::from_corners(
                        at(start.0.min(x), start.1.min(y)),
                        at(start.0.max(x) + 1, start.1.max(y) + 1),
                    );

                    assert_plates_are_apart(&mut desk, frame, at(width, height));
                }

                hand = to;
            }

            desk.press("escape");
            desk.let_go_at(hand.0, hand.1);
        }

        desk.press("escape");
    }
}

/// Neither the size nor the loupe hides a pixel, as long as there is any room outside.
fn assert_plates_are_apart(desk: &mut Desk<'_>, frame: Bounds<Pixels>, corner: Point<Pixels>) {
    let display = Bounds::from_corners(Point::default(), corner);
    let [flag, loupe] = ["region-size", "region-loupe"].map(|id| {
        let place = desk.find(0, id).unwrap().bounds();

        assert!(place.is_contained_within(&display.dilate(px(0.1))), "{id}");
        place
    });
    // The distance to the frame, and to the edge of the display.
    let has_room = |plate: Size<Pixels>, distance: f32| {
        let (width, height) = (plate.width + px(distance), plate.height + px(distance));

        frame.left() >= width
            || display.right() - frame.right() >= width
            || frame.top() >= height
            || display.bottom() - frame.bottom() >= height
    };

    if has_room(flag.size, 18.) {
        assert!(!flag.intersects(&frame), "size {flag:?} on {frame:?}");
    }

    // The size may stand between the frame and the loupe.
    if has_room(loupe.size + size(px(0.), flag.size.height), 40.) {
        assert!(!loupe.intersects(&frame), "loupe {loupe:?} on {frame:?}");
    }

    if let Some(hint) = desk.find(0, "region-hint") {
        for place in [flag, loupe, frame] {
            assert!(!hint.bounds().intersects(&place), "hint on {place:?}");
        }
    }

    assert!(!loupe.intersects(&flag), "{loupe:?} on {flag:?}");
}

/// With all movements: the loupe glides to its place and never leaps.
#[gpui_kit::test]
fn the_loupe_glides_out_of_the_frame(cx: &mut TestAppContext) {
    const FRAME: Duration = Duration::from_millis(16);

    fn next_frame(desk: &mut Desk<'_>) -> Point<Pixels> {
        desk.cx.executor().advance_clock(FRAME);
        desk.on(0, TestWindowExt::render_frame);
        desk.find(0, "region-loupe").unwrap().bounds().center()
    }

    let mut desk = Desk::open(cx);

    desk.point_at(300, 300);
    desk.cx.update(|cx| cx.set_reduce_motion(false));
    desk.hold_at(300, 300);

    // A quick hand goes to the corner of the display, where there is no room beside it.
    let mut last = next_frame(&mut desk);
    let mut steps = Vec::new();

    for step in 1..60 {
        let along = |length: i32| 300 + length * step.min(20) / 20;

        desk.on(0, |window, cx| {
            window.pointer_move(at(along(979), along(659)), Some(MouseButton::Left), cx);
        });

        let next = next_frame(&mut desk);

        steps.push((next - last).magnitude());
        last = next;
    }

    assert!(steps.iter().all(|step| *step < 200.), "{steps:?}");
    assert!(*steps.last().unwrap() < 0.5, "it does not come to rest");
}

/// With all movements: a quick hand at an edge cannot push the loupe off the display.
#[gpui_kit::test]
fn the_loupe_glides_within_the_display(cx: &mut TestAppContext) {
    // It may touch an edge, which does not count as inside.
    let display = rect(px(0.), px(0.), px(1280.), px(960.)).dilate(px(0.1));
    let mut desk = Desk::open(cx);

    desk.point_at(300, 300);
    desk.cx.update(|cx| cx.set_reduce_motion(false));
    desk.hold_at(300, 300);

    for (from, to) in [((700, 500), (10, 60)), ((10, 60), (1270, 940))] {
        for step in 0..40 {
            let along = |from: i32, to: i32| from + (to - from) * step.min(12) / 12;
            let hand = at(along(from.0, to.0), along(from.1, to.1));

            desk.on(0, |window, cx| {
                window.pointer_move(hand, Some(MouseButton::Left), cx);
            });
            desk.cx.executor().advance_clock(Duration::from_millis(16));
            desk.on(0, TestWindowExt::render_frame);

            let place = desk.find(0, "region-loupe").unwrap().bounds();

            assert!(
                place.is_contained_within(&display),
                "{place:?} with the hand at {hand:?}"
            );
        }
    }
}

/// The instruction for the hand goes before the one for the keys comes.
#[gpui_kit::test]
fn instructions_take_turns(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx);

    desk.point_at(100, 100);
    desk.cx.update(|cx| cx.set_reduce_motion(false));
    desk.on(0, |window, cx| window.press("right", cx));

    for _ in 0..30 {
        desk.cx.run_until_parked();
        desk.on(0, TestWindowExt::render_frame);

        let count = desk.on(0, |window, _| {
            window
                .find_all("region-hint")
                .iter()
                .filter(|hint| hint.visible())
                .count()
        });

        assert!(count <= 1, "two instructions show through each other");
        desk.cx.executor().advance_clock(Duration::from_millis(16));
    }

    assert!(desk.lesson().unwrap().starts_with("Space sets a corner"));
}

#[gpui_kit::test]
fn the_pictures_are_released_with_the_overlays(cx: &mut TestAppContext) {
    let desk = Desk::open_on_two(cx);
    let pictures = desk.cx.update(|cx| {
        let desk = desk.selection.desk.read(cx);

        [0, 1].map(|screen| Arc::clone(desk.picture(screen).unwrap()))
    });
    let weak = pictures.iter().map(Arc::downgrade).collect::<Vec<_>>();
    let Desk {
        cx,
        selection,
        overlays,
        ..
    } = desk;

    drop(pictures);

    for overlay in overlays {
        overlay
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
    }

    cx.update(|cx| selection.release_pictures(cx));
    cx.run_until_parked();

    assert!(weak.iter().all(|picture| picture.upgrade().is_none()));
    assert_eq!(
        Rc::strong_count(&selection.table),
        2,
        "only the selection and its desk are left"
    );
}
