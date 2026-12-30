//! The software driver, the displays of a Wayland compositor, the X server, and what the window
//! manager makes of a hidden window.

mod screen;

use std::sync::{Mutex, MutexGuard, PoisonError};

use gpui_kit::DisplayId;
use image::RgbaImage;
use x11rb::protocol::{
    Event,
    xproto::{
        ChangeWindowAttributesAux, ConfigureWindowAux, CreateWindowAux, GrabMode, GrabStatus,
        Property, WindowClass,
    },
};

use super::*;

const ICONIC_STATE: u32 = 3;

/// Reach the X server, and keep the other tests from moving the focus and the windows meanwhile.
///
/// What a test changes for the whole display it takes back with `sync` and not with `flush`.
/// Otherwise the X server can answer the next test first.
///
/// The guard knows whether the window manager was seen at work.
fn connect() -> (MutexGuard<'static, bool>, Rc<X11>) {
    static DESKTOP: Mutex<bool> = Mutex::new(false);

    let mut alone = DESKTOP.lock().unwrap_or_else(PoisonError::into_inner);
    let (connection, screen) = x11rb::connect(None).unwrap();
    let root = connection.setup().roots[screen].root;

    let x11 = Rc::new(X11 {
        connection,
        root,
        scale: 1.0,
        blends: false,
    });

    *alone = *alone || has_window_manager(&x11);
    assert!(*alone, "no window manager is running");
    // The frame around a window of the test before can stay for a moment and cover what comes next.
    wait_until("empty", || {
        x11.stacking().is_ok_and(|windows| windows.is_empty())
    });

    (alone, x11)
}

/// Wait for the window manager, which may have been started together with the tests.
fn has_window_manager(x11: &Rc<X11>) -> bool {
    const ATTEMPTS: u32 = 10;

    // It can forget a window for good that opens too early, so every attempt opens another one.
    (0..ATTEMPTS).any(|_| {
        let window = open_window(x11);
        let is_managed = comes_true(|| is_listed(&window));

        x11.connection.destroy_window(window.id).unwrap();
        is_managed
    })
}

fn open_window(x11: &Rc<X11>) -> NativeWindow {
    let id = x11.connection.generate_id().unwrap();

    x11.connection
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            id,
            x11.root,
            0,
            0,
            320,
            240,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )
        .unwrap();
    x11.connection.map_window(id).unwrap();
    x11.connection.flush().unwrap();

    NativeWindow {
        x11: Rc::clone(x11),
        id,
        scale: 1.0,
        shadow: px(0.),
        filling: None,
    }
}

fn ask_window_manager(window: &NativeWindow, message: &str, data: [u32; 5]) {
    let x11 = &window.x11;
    let message = x11.atom(message).unwrap();

    x11.connection
        .send_event(
            false,
            x11.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ClientMessageEvent::new(32, window.id, message, data),
        )
        .unwrap();
    x11.connection.flush().unwrap();
}

fn minimize(window: &NativeWindow) {
    ask_window_manager(window, "WM_CHANGE_STATE", [ICONIC_STATE, 0, 0, 0, 0]);
}

fn restore(window: &NativeWindow, filling: Filling) {
    const REMOVE: u32 = 0;

    let [first, second] = window.x11.states(filling).unwrap();

    ask_window_manager(window, "_NET_WM_STATE", [REMOVE, first, second, 1, 0]);
}

/// Whether a taskbar would list the window.
fn is_listed(window: &NativeWindow) -> bool {
    let x11 = &window.x11;
    let clients = x11.atom("_NET_CLIENT_LIST").unwrap();

    x11.connection
        .get_property(false, x11.root, clients, AtomEnum::WINDOW, 0, u32::MAX)
        .unwrap()
        .reply()
        .unwrap()
        .value32()
        .is_some_and(|mut listed| listed.any(|id| id == window.id))
}

fn comes_true(is_reached: impl Fn() -> bool) -> bool {
    (0..SETTLE_ATTEMPTS).any(|_| {
        let is_there = is_reached();

        if !is_there {
            std::thread::sleep(SETTLE_INTERVAL);
        }

        is_there
    })
}

fn wait_until(what: &str, is_reached: impl Fn() -> bool) {
    assert!(
        comes_true(is_reached),
        "the window manager never got there: {what}"
    );
}

#[test]
fn the_software_driver_of_the_running_architecture_is_preferred() {
    let system = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let directories = [
        system.path().join("missing"),
        system.path().to_owned(),
        local.path().to_owned(),
    ];
    let own = format!("lvp_icd.{}.json", std::env::consts::ARCH);

    for name in ["radeon_icd.json", "lvp_icd.json.bak", "libvulkan_lvp.so"] {
        std::fs::write(system.path().join(name), "").unwrap();
    }

    assert_eq!(software_vulkan_driver(&directories), None);

    // Every file fits better than the ones before it, wherever it is.
    for path in [
        system.path().join("lvp_icd.other.json"),
        local.path().join("lvp_icd.json"),
        system.path().join("lvp_icd.json"),
        local.path().join(&own),
        system.path().join(&own),
    ] {
        std::fs::write(&path, "").unwrap();
        assert_eq!(software_vulkan_driver(&directories), Some(path));
    }
}

/// A display of a compositor that gives no names.
#[derive(Debug)]
struct Nameless(u64);

impl PlatformDisplay for Nameless {
    fn id(&self) -> DisplayId {
        DisplayId::new(self.0)
    }

    fn uuid(&self) -> Result<Uuid> {
        anyhow::bail!("it has no name")
    }

    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::default()
    }

    fn refresh_interval(&self) -> Option<Duration> {
        None
    }
}

fn nameless<const COUNT: usize>(ids: [u64; COUNT]) -> [Rc<dyn PlatformDisplay>; COUNT] {
    ids.map(|id| Rc::new(Nameless(id)) as Rc<dyn PlatformDisplay>)
}

#[test]
fn a_display_without_a_name_is_found_by_its_number() {
    // The interface can list them in another order than the compositor.
    let displays = nameless([9, 4]);
    let found = |number| numbered(&displays, number).map(|display| u64::from(display.id()));

    assert_eq!([0, 1, 2].map(found), [Some(4), Some(9), None]);
}

#[test]
fn a_slip_never_goes_to_a_display_that_gave_no_picture() {
    let displays = nameless([4, 9]);
    // This is the first one. The other one is switched off.
    let screens = [CapturedScreen::from_preview(RgbaImage::new(2, 1), (0, 0))];
    let beside = |recorded| frame::another(DisplayId::new(recorded), &screens, &displays);

    assert_eq!(beside(4), None);
    assert_eq!(beside(9), Some(DisplayId::new(4)));
}

#[test]
fn another_attempt_repeats_the_first_action_only_if_it_has_not_happened() {
    let repeated =
        |arguments: &[&str], owed| arguments_of_retry(arguments.iter().map(OsString::from), owed);
    let others = ["--renderer", "auto", "--require-proxy"];

    for start in [&["--start", "clipboard"], &["--start=clipboard"] as &[&str]] {
        let arguments = [&others[..2], start, &others[2..]].concat();

        assert_eq!(repeated(&arguments, None), others);

        // Another start can want something else by now.
        for (task, start) in [
            (Task::Clipboard, "--start=clipboard"),
            (Task::Region, "--start=region"),
        ] {
            assert_eq!(
                repeated(&arguments, Some(task)),
                [&[start], &others[..]].concat()
            );
        }
    }

    assert_eq!(repeated(&["--background"], None), [""; 0]);
    assert_eq!(repeated(&[], Some(Task::Screen)), ["--start=screen"]);
}

#[test]
#[ignore = "requires an X server with a window manager"]
fn a_minimized_window_can_be_hidden_and_comes_back_on_the_screen() {
    let (_alone, x11) = connect();
    let window = open_window(&x11);

    wait_until("shown", || window.is_on_screen() && is_listed(&window));
    minimize(&window);
    wait_until("minimized", || !window.is_on_screen());
    assert!(is_listed(&window));

    let hidden = window.clone().hide(None);

    wait_until("hidden", || !is_listed(&window));
    assert!(!window.is_on_screen());

    hidden.show();
    wait_until("shown again", || {
        window.is_on_screen() && is_listed(&window)
    });
}

/// What happens to the opacity until the window comes or goes.
fn changes_of_opacity(x11: &X11) -> Vec<Property> {
    let opacity = x11.atom(OPACITY).unwrap();
    let mut changes = Vec::new();

    for _ in 0..SETTLE_ATTEMPTS {
        while let Some(event) = x11.connection.poll_for_event().unwrap() {
            match event {
                Event::PropertyNotify(notice) if notice.atom == opacity => {
                    changes.push(notice.state);
                }

                Event::MapNotify(_) | Event::UnmapNotify(_) => return changes,

                _ => {}
            }
        }

        std::thread::sleep(SETTLE_INTERVAL);
    }

    panic!("the window neither came nor went");
}

#[test]
#[ignore = "requires an X server with a window manager"]
fn a_hidden_window_leaves_no_fading_picture_and_comes_back_opaque() {
    let (_alone, x11) = connect();
    let window = open_window(&x11);
    let events = EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE;

    wait_until("shown", || window.is_on_screen());
    x11.connection
        .change_window_attributes(
            window.id,
            &ChangeWindowAttributesAux::new().event_mask(events),
        )
        .unwrap();

    // Without a place, the window comes back on a shorter way.
    for is_placed in [true, false] {
        let mut hidden = window.clone().hide(None);

        assert_eq!(changes_of_opacity(&x11), [Property::NEW_VALUE]);
        assert!(hidden.position.is_some());
        hidden.place = hidden.place.filter(|_| is_placed);
        hidden.show();
        assert_eq!(changes_of_opacity(&x11), [Property::DELETE]);
        wait_until("shown again", || window.is_on_screen());
    }
}

/// Nobody can hide it before it closes, so `KWin` has to know that before.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_slip_asks_for_no_animation_at_its_end() {
    let (_alone, x11) = connect();
    let slip = open_window(&x11);

    wait_until("shown", || slip.is_on_screen());
    slip.float(false);
    assert_eq!(x11.number(slip.id, WITHOUT_ANIMATION), Some(1));
}

/// The picture of a region flies to this place, while the window is on its way back there.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_hidden_window_knows_its_place_and_returns_to_it() {
    let (_alone, x11) = connect();
    let window = open_window(&x11);
    let place = || x11.position(window.id).unwrap();

    wait_until("shown", || window.is_on_screen());
    x11.connection
        .configure_window(window.id, &ConfigureWindowAux::new().x(320).y(240))
        .unwrap();
    // The window manager puts its frame there, and the content begins within that frame.
    wait_until("moved", || {
        (320..400).contains(&place().0) && (240..320).contains(&place().1)
    });

    let moved = place();
    let hidden = window.clone().hide(None);

    assert_eq!(hidden.position(), Some(moved));
    hidden.show();
    wait_until("back at its place", || {
        window.is_on_screen() && place() == moved
    });
}

/// Whoever restores the window later finds it where it was before, and not in a corner.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_that_filled_the_screen_remembers_its_smaller_place() {
    let (_alone, x11) = connect();

    for filling in [Filling::WorkArea, Filling::Display] {
        let window = NativeWindow {
            filling: Some(filling),
            ..open_window(&x11)
        };
        let width = || {
            let geometry = x11.connection.get_geometry(window.id).unwrap();

            u32::from(geometry.reply().unwrap().width)
        };
        let smaller = Bounds::new(point(px(320.), px(240.)), size(px(400.), px(300.)));

        wait_until("shown", || window.is_on_screen());
        x11.fill(window.id, filling).unwrap();
        wait_until("large", || width() > 400);

        let hidden = window.clone().hide(Some(smaller));

        wait_until("hidden", || !window.is_on_screen());
        hidden.show();
        wait_until("large again", || window.is_on_screen() && width() > 400);
        restore(&window, filling);
        wait_until("back at its place", || {
            width() == 400 && x11.position(window.id).unwrap() == (320, 240)
        });
    }
}

/// Three windows on top of each other, the first one at the bottom.
fn pile(x11: &Rc<X11>) -> [NativeWindow; 3] {
    let windows = [(); 3].map(|()| {
        let window = open_window(x11);

        wait_until("shown", || window.is_on_screen() && is_listed(&window));
        // Some window managers put a new window behind the one in use.
        ask_window_manager(&window, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
        wait_until("in use", || window.has_keyboard() == Some(true));
        window
    });
    let ids = windows.each_ref().map(|window| window.id);

    wait_until("in a pile", || order(&windows) == ids);
    windows
}

/// The order of these windows among each other, from the lowest to the topmost.
fn order(windows: &[NativeWindow]) -> Vec<u32> {
    let mut stacking = windows[0].x11.stacking().unwrap();

    stacking.retain(|id| windows.iter().any(|window| window.id == *id));
    stacking
}

/// Openbox puts a window at the very bottom that was only to go behind another one.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_comes_back_between_the_others_without_the_keyboard() {
    let (_alone, x11) = connect();
    let windows = pile(&x11);
    let [_, between, front] = &windows;
    let before = windows.each_ref().map(|window| window.id);

    assert_eq!(order(&windows), before);
    ask_window_manager(front, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
    wait_until("in use", || front.has_keyboard() == Some(true));

    let hidden = between.clone().hide(None);

    wait_until("hidden", || !is_listed(between));

    let mut comeback = hidden.come_back();

    wait_until("back in its place", || {
        between.is_on_screen() && order(&windows).len() == before.len()
    });

    for _ in 0..COMEBACK_CHECKS {
        comeback.correct();
        std::thread::sleep(SETTLE_INTERVAL);
    }

    assert_eq!(order(&windows), before);
    assert_eq!(front.has_keyboard(), Some(true));
    assert_eq!(between.has_keyboard(), Some(false));
}

/// During a recording the user goes on working, and may need a window that was behind.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_that_comes_back_leaves_the_program_in_use_in_front() {
    let (_alone, x11) = connect();

    for (place, raised, expected) in [
        (1, 0, [1, 2, 0]),
        // It was in front of all others.
        (2, 0, [1, 2, 0]),
        (2, 1, [0, 2, 1]),
    ] {
        let windows = pile(&x11);
        let ids = windows.each_ref().map(|window| window.id);
        let (hidden, raised) = (&windows[place], &windows[raised]);
        let away = hidden.clone().hide(None);

        wait_until("hidden", || !is_listed(hidden));
        ask_window_manager(raised, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
        wait_until("another one in use", || {
            raised.has_keyboard() == Some(true) && order(&windows).last() == Some(&raised.id)
        });

        let mut comeback = away.come_back();

        wait_until("back", || {
            hidden.is_on_screen() && order(&windows).len() == ids.len()
        });

        for _ in 0..COMEBACK_CHECKS {
            comeback.correct();
            std::thread::sleep(SETTLE_INTERVAL);
        }

        assert_eq!(order(&windows), expected.map(|index| ids[index]));
        assert_eq!(raised.has_keyboard(), Some(true));

        for id in ids {
            x11.connection.destroy_window(id).unwrap();
        }
    }
}

/// Xfwm4 has no message for that, and puts every window in a frame.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_goes_below_another_one_without_the_message_of_pagers() {
    let (_alone, x11) = connect();
    let windows = pile(&x11);
    let [first, second, third] = windows.each_ref().map(|window| window.id);

    x11.restack(third, first).unwrap();
    wait_until("below", || order(&windows) == [third, first, second]);

    // A program can end at any moment.
    x11.connection.destroy_window(first).unwrap();
    wait_until("gone", || !is_listed(&windows[0]));
    x11.restack(second, first).unwrap();
    x11.restack(first, second).unwrap();
    assert_eq!(order(&windows), [third, second]);
}

#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_that_is_gone_does_not_keep_the_others_from_their_places() {
    let (_alone, x11) = connect();
    let windows = pile(&x11);
    let [window, behind, gone] = windows.each_ref().map(|window| window.id);
    let mut surroundings = Surroundings {
        in_front: None,
        behind: vec![behind, gone],
    };

    x11.connection.destroy_window(gone).unwrap();
    wait_until("gone", || !is_listed(&windows[2]));
    x11.stand_between(window, &mut surroundings).unwrap();
    wait_until("behind", || order(&windows) == [behind, window]);
}

/// A shortcut grabs the keyboard, and the server tells that like a change of the focus.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_shortcut_that_is_held_down_does_not_move_the_keyboard() {
    let (_alone, x11) = connect();
    let window = open_window(&x11);
    let events = ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE);

    wait_until("shown", || window.is_on_screen());
    ask_window_manager(&window, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
    wait_until("in use", || window.has_keyboard() == Some(true));
    x11.connection
        .change_window_attributes(window.id, &events)
        .unwrap();

    let grabbing = x11.connection.grab_keyboard(
        false,
        x11.root,
        x11rb::CURRENT_TIME,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    );

    assert_eq!(
        grabbing.unwrap().reply().unwrap().status,
        GrabStatus::SUCCESS
    );
    wait_until("told that the focus is gone", || {
        std::iter::from_fn(|| x11.connection.poll_for_event().unwrap())
            .any(|event| matches!(event, Event::FocusOut(_)))
    });
    assert_eq!(window.has_keyboard(), Some(true));
    x11.connection.ungrab_keyboard(x11rb::CURRENT_TIME).unwrap();
    x11.connection.flush().unwrap();
}

/// Mutter keeps the windows of other desktops mapped, so only the number tells where they are.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_on_another_desktop_is_not_on_the_screen_until_it_is_brought_here() {
    let (_alone, x11) = connect();
    let window = open_window(&x11);

    wait_until("shown", || {
        window.is_on_screen() && x11.desktop(window.id).is_some()
    });

    let here = x11.desktop(window.id).unwrap();

    x11.stand_on(window.id, here + 1).unwrap();
    x11.connection.flush().unwrap();
    assert!(x11.is_viewable(window.id));
    assert!(!window.is_on_screen());
    x11.stand_on(window.id, EVERY_DESKTOP).unwrap();
    assert!(window.is_on_screen());

    ask_window_manager(&window, "_NET_WM_DESKTOP", [here + 1, 2, 0, 0, 0]);
    wait_until("gone", || !window.is_on_screen());
    window.come_here(false);
    wait_until("here", || {
        window.is_on_screen() && x11.desktop(window.id) == Some(here)
    });
}

/// A message from the program itself would only make the taskbar point at the window.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_window_that_was_asked_for_comes_to_the_front() {
    let (_alone, x11) = connect();
    let windows = pile(&x11);
    let [window, _, front] = &windows;

    for is_minimized in [false, true] {
        ask_window_manager(front, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
        wait_until("another one in use", || {
            front.has_keyboard() == Some(true) && order(&windows).last() == Some(&front.id)
        });

        if is_minimized {
            minimize(window);
            wait_until("minimized", || !window.is_on_screen());
        }

        window.come_here(false);
        std::thread::sleep(SETTLE_INTERVAL);
        assert_eq!(front.has_keyboard(), Some(true));
        window.come_here(true);
        wait_until("in front", || {
            window.is_on_screen()
                && window.has_keyboard() == Some(true)
                && order(&windows).last() == Some(&window.id)
        });
    }
}

/// A compositor in a window of an X11 desktop can have a display with the same place and size.
#[test]
#[ignore = "requires an X server with a window manager"]
fn a_region_of_a_compositor_is_never_recorded_from_the_x_server() {
    use sharer::{
        capture::{NormalizedRegion, RegionCapturer, freeze_displays},
        config::CaptureResolution,
    };

    let (_alone, _) = connect();
    let outside = freeze_displays().unwrap().swap_remove(0);
    let (width, height) = outside.selector_dimensions();
    let picture = image::RgbaImage::new(width, height);
    let inside = CapturedScreen::from_preview(picture, outside.selector_position());
    let record = |screen: &CapturedScreen| {
        let middle = NormalizedRegion::new([0.25, 0.25, 0.5, 0.5]);
        let region = screen.chosen_region(middle).unwrap();

        RegionCapturer::new(
            &region,
            CaptureResolution::Native,
            false,
            std::time::Instant::now,
        )
    };

    assert!(record(&outside).unwrap().capture_rgba().unwrap().is_some());
    assert_eq!(
        record(&inside).unwrap_err().to_string(),
        "the displays changed after the region was selected"
    );
}
