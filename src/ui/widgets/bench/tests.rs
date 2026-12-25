//! What lies on the bench, and how it gets there.

#[cfg(feature = "driver")]
use std::time::Duration;

use gpui_kit::point;
#[cfg(feature = "driver")]
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle, test::TestWindowExt as _};
#[cfg(feature = "driver")]
use sharer::capture::DisplayLayout;

use super::{displays::one_display, *};
#[cfg(feature = "driver")]
use crate::ui;

fn room(width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(Point::default(), size(px(width), px(height)))
}

fn scene(identity: &'static str, exhibit: Exhibit) -> Scene {
    Scene {
        identity: identity.into(),
        exhibit,
        travel: Travel::Here,
        file: None,
        playtime: None,
        is_pressable: false,
        label: "".into(),
    }
}

/// An empty bench in its own window. Things move, unlike in the tests of the pages.
#[cfg(feature = "driver")]
fn empty_bench(cx: &mut TestAppContext) -> WindowHandle<Bench> {
    cx.update(ui::init);
    cx.open_window(size(px(800.), px(600.)), |_, _| {
        Bench::new(scene("empty", Exhibit::Awaited))
    })
}

/// Draw a frame after this time. Returns how far the picture in flight has come.
///
/// It starts at the left edge of the window.
#[cfg(feature = "driver")]
fn share_after(millis: u64, window: WindowHandle<Bench>, cx: &mut TestAppContext) -> Option<f32> {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.update_window(window.into(), |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .unwrap();

    window
        .update(cx, |bench, _, _| {
            let course = bench.flight.as_ref()?.painted()?;

            Some(course.at.frame.left() / bench.picture_area.get().left())
        })
        .unwrap()
}

#[cfg(feature = "driver")]
fn is_settled(window: WindowHandle<Bench>, cx: &mut TestAppContext) -> bool {
    window
        .update(cx, |bench, _, _| bench.settled == Some(bench.arrivals))
        .unwrap()
}

/// What the page does in every frame while a chosen region is the latest thing.
#[cfg(feature = "driver")]
fn show_region(
    from: Option<Bounds<Pixels>>,
    is_visible: bool,
    window: WindowHandle<Bench>,
    cx: &mut TestAppContext,
) {
    window
        .update(cx, |bench, _, cx| {
            let picture = Exhibit::Picture(Picture::sample(320, 240));

            bench.show(scene("region/1", picture));
            bench.receive(from, is_visible);
            cx.notify();
        })
        .unwrap();
}

#[cfg(feature = "driver")]
fn chosen() -> Bounds<Pixels> {
    room(320., 240.)
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn a_chosen_region_flies_once_and_is_measured_afterwards(cx: &mut TestAppContext) {
    let window = empty_bench(cx);

    // Nobody sees a hidden window, so nothing moves.
    show_region(Some(chosen()), false, window, cx);
    assert_eq!(share_after(0, window, cx), Some(0.));
    assert_eq!(share_after(500, window, cx), Some(0.));

    show_region(Some(chosen()), true, window, cx);
    assert_eq!(share_after(0, window, cx), Some(0.));
    let early = share_after(60, window, cx).unwrap();
    let late = share_after(120, window, cx).unwrap();

    assert!(0. < early && early < late && late < 1., "{early}, {late}");
    assert!(!is_settled(window, cx));

    // The file takes over in the middle of the way and changes nothing.
    show_region(Some(chosen()), true, window, cx);
    assert!(share_after(16, window, cx).unwrap() > late);
    assert_eq!(share_after(2000, window, cx), None);
    share_after(2000, window, cx);
    assert!(is_settled(window, cx));

    // It stays where it is, also when the page is drawn again.
    show_region(Some(chosen()), true, window, cx);
    assert_eq!(share_after(16, window, cx), None);
    assert!(is_settled(window, cx));
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn only_a_picture_that_waits_is_put_down_without_a_place(cx: &mut TestAppContext) {
    let window = empty_bench(cx);

    // The window comes back on another page, so nobody sees the picture arrive.
    show_region(Some(chosen()), false, window, cx);
    assert_eq!(share_after(16, window, cx), Some(0.));
    show_region(None, true, window, cx);
    assert_eq!(share_after(16, window, cx), None);
    share_after(16, window, cx);
    share_after(2000, window, cx);
    assert!(is_settled(window, cx));

    // Something else begins while the picture is on its way.
    let window = empty_bench(cx);

    show_region(Some(chosen()), true, window, cx);
    share_after(16, window, cx);
    let before = share_after(100, window, cx).unwrap();

    show_region(None, true, window, cx);
    assert!(share_after(16, window, cx).unwrap() > before);
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn reduced_motion_puts_the_picture_down_at_once(cx: &mut TestAppContext) {
    let window = empty_bench(cx);

    cx.update(|cx| cx.set_reduce_motion(true));
    show_region(Some(chosen()), true, window, cx);
    assert_eq!(share_after(16, window, cx), None);
    assert!(is_settled(window, cx));
}

/// Show this for a while. Returns whether the exhibit was measured in every frame.
#[cfg(feature = "driver")]
fn stays_measured(
    identity: &'static str,
    exhibit: Exhibit,
    window: WindowHandle<Bench>,
    cx: &mut TestAppContext,
) -> bool {
    window
        .update(cx, |bench, _, cx| {
            bench.show(scene(identity, exhibit));
            cx.notify();
        })
        .unwrap();

    (0..8).all(|_| {
        share_after(16, window, cx);
        window
            .update(cx, |bench, _, _| {
                bench.drawn.is_some_and(|frame| frame.measured >= 1.)
            })
            .unwrap()
    })
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn a_file_that_is_read_again_is_not_measured_again(cx: &mut TestAppContext) {
    let window = empty_bench(cx);
    let picture = || Exhibit::Picture(Picture::sample(320, 240));

    assert!(!stays_measured("capture", picture(), window, cx));
    share_after(2000, window, cx);
    assert!(stays_measured("capture", picture(), window, cx));
    assert!(stays_measured("capture", Exhibit::Awaited, window, cx));
    assert!(stays_measured("capture", picture(), window, cx));
    assert!(!stays_measured("other", Exhibit::Awaited, window, cx));
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn the_displays_are_measured_again_after_a_result_has_left(cx: &mut TestAppContext) {
    let window = empty_bench(cx);
    let picture = Exhibit::Picture(Picture::sample(320, 240));
    let idle = || Exhibit::Idle {
        invitation: Invitation {
            title: "".into(),
            shortcut: None,
            detail: "".into(),
        },
        aim: None,
        goes_to: Place::Here,
        layout: Arc::default(),
    };

    assert!(!stays_measured("capture", picture, window, cx));
    share_after(2000, window, cx);
    assert!(!stays_measured("idle", idle(), window, cx));
    share_after(2000, window, cx);
    assert!(stays_measured("idle", idle(), window, cx));
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn a_ruler_without_anything_to_state_leaves_its_room(cx: &mut TestAppContext) {
    let window = empty_bench(cx);
    let ruler_after = |exhibit: Exhibit, travel, cx: &mut TestAppContext| {
        window
            .update(cx, |bench, _, cx| {
                bench.show(Scene {
                    travel,
                    ..scene("exhibit", exhibit)
                });
                cx.notify();
            })
            .unwrap();
        share_after(16, window, cx);
        share_after(2000, window, cx);
        window.update(cx, |bench, _, _| bench.rulers).unwrap()
    };
    let file = || Exhibit::File {
        excerpt: None,
        name: "notes.pdf".into(),
        detail: "".into(),
    };
    let region = |extent| Exhibit::Recording {
        still: None,
        extent,
    };

    assert_eq!(ruler_after(file(), Travel::Here, cx), (false, false));
    assert_eq!(ruler_after(file(), Travel::Sending(0.2), cx), (true, false));
    assert_eq!(ruler_after(file(), Travel::Failed, cx), (true, false));
    assert_eq!(ruler_after(file(), Travel::Public, cx), (false, false));
    // What comes next is not known yet, so nothing moves for it.
    assert_eq!(
        ruler_after(Exhibit::Awaited, Travel::Here, cx),
        (false, false)
    );
    assert_eq!(
        ruler_after(region(Some((640, 480))), Travel::Here, cx),
        (true, true)
    );
    assert_eq!(ruler_after(region(None), Travel::Here, cx), (false, false));
}

/// A small picture at the left edge of the window.
fn arrival() -> Arrival {
    let picture = Picture::sample(40, 30);

    Arrival {
        from: Course::rest(Pose::thumbnail(picture.kept(), room(40., 30.))),
        picture,
    }
}

#[test]
fn a_picture_that_is_known_already_bridges_the_decoding() {
    let mut bench = Bench::new(scene("first", Exhibit::Awaited));

    bench.expect(Some(arrival()));
    bench.show(scene("second", Exhibit::Awaited));
    assert!(bench.picture().is_some());

    // The picture belongs to that exhibit only.
    bench.show(scene("third", Exhibit::Awaited));
    assert!(bench.picture().is_none());
    assert!(bench.flight.is_none());
}

#[test]
fn a_picture_that_comes_back_is_not_measured_again() {
    let mut bench = Bench::new(scene("first", Exhibit::Picture(Picture::sample(400, 300))));

    bench.expect(Some(arrival()));
    bench.show(scene("first", Exhibit::Awaited));
    assert!(bench.flight.is_some());
    assert_eq!(bench.settled, Some(bench.arrivals));
    // The small copy is no reason to give up the better one.
    assert_eq!(bench.picture().unwrap().natural, (400, 300));
}

#[test]
fn an_arrival_is_meant_for_the_next_scene_only() {
    let mut bench = Bench::new(scene("first", Exhibit::Awaited));

    bench.expect(None);
    bench.show(scene("second", Exhibit::Awaited));
    assert!(bench.flight.is_none());

    bench.expect(Some(arrival()));
    bench.show(scene("second", Exhibit::Awaited));
    bench.show(scene("third", Exhibit::Awaited));
    assert!(bench.flight.is_none(), "it came too late");
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn a_picture_from_another_page_can_turn_around_or_be_put_down(cx: &mut TestAppContext) {
    let window = empty_bench(cx);
    let expect = |arrival, cx: &mut TestAppContext| {
        window
            .update(cx, |bench, _, cx| {
                let before = bench.departure();

                bench.expect(arrival);
                bench.show(scene("record", Exhibit::Awaited));
                // The page says so in every frame, and it means only what comes from the screen.
                bench.receive(None, true);
                cx.notify();

                before
            })
            .unwrap()
    };

    assert!(expect(Some(arrival()), cx).is_none());
    assert_eq!(share_after(0, window, cx), Some(0.));
    let share = share_after(100, window, cx).unwrap();

    assert!(0. < share && share < 1., "{share}");
    assert!(!is_settled(window, cx));

    // It leaves from where it is, and not from the place that it never reached.
    let left = expect(None, cx).unwrap().from.at.frame.left();
    let area = window
        .update(cx, |bench, _, _| bench.picture_area.get())
        .unwrap();

    assert!(px(0.) < left && left < area.left(), "{left}");
    assert_eq!(share_after(16, window, cx), None);

    // The picture stays until its file has been read, and leaves from its place.
    let last = expect(None, cx).unwrap();

    assert_eq!(last.from, Course::rest(Pose::bench(&last.picture, area)));
}

#[test]
fn words_move_below_a_display_that_is_too_small_for_them() {
    let words = size(px(240.), px(110.));
    let displays = one_display(1920, 1080);

    let (large, inside) = arrange(room(620., 480.), words, &displays);
    let (small, below) = arrange(room(270., 400.), words, &displays);
    let (none, alone) = arrange(room(270., 150.), words, &displays);

    let frame = large.unwrap().region();

    assert!(
        frame.contains(&inside) && frame.contains(&(inside + point(words.width, words.height)))
    );
    let small = small.unwrap().in_use;

    assert_eq!(below.y, small.bottom() + AIR);
    assert_eq!(
        small.top(),
        px(400.) - (below.y + words.height),
        "both are in the middle"
    );
    assert!(none.is_none());
    assert_eq!(alone.y, px(20.));
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn the_rulers_measure_the_display_in_use_and_not_the_whole_desktop(cx: &mut TestAppContext) {
    let window = empty_bench(cx);
    let display = |left, pixels, is_in_use| DisplayLayout {
        place: [left, 0., 1000., 800.],
        pixels,
        is_in_use,
    };
    let layout = DesktopLayout {
        displays: vec![
            display(0., (1000, 800), false),
            display(1000., (1500, 1200), true),
        ],
        windows: Vec::new(),
    };
    let pixels = window
        .update(cx, |_, window, cx| {
            let known = Displays::read(&layout, window, cx).pixels();

            (known, Displays::read(&DesktopLayout::default(), window, cx))
        })
        .unwrap();

    assert_eq!(pixels.0, Some(size(1500., 1200.)));
    assert!(pixels.1.pixels().is_some(), "the toolkit knows one as well");
}

#[cfg(feature = "driver")]
#[gpui_kit::test]
fn the_head_of_an_upload_reaches_the_end_before_the_place_changes(cx: &mut TestAppContext) {
    let window = empty_bench(cx);
    let travel = |travel, cx: &mut TestAppContext| {
        window
            .update(cx, |bench, _, cx| {
                bench.show(Scene {
                    travel,
                    ..scene("capture", Exhibit::Picture(Picture::sample(320, 240)))
                });
                cx.notify();
            })
            .unwrap();
        share_after(16, window, cx);
        window.update(cx, |bench, _, _| bench.drawn.unwrap())
    };

    travel(Travel::Sending(0.), cx).unwrap();
    travel(Travel::Sending(0.2), cx).unwrap();
    let mut last = 0.;

    for _ in 0..200 {
        let frame = travel(Travel::Public, cx).unwrap();

        assert!(frame.shared >= last, "it never goes back");
        assert_ne!(frame.is_sending, frame.is_public);
        last = frame.shared;

        if frame.is_public {
            assert!(frame.shared > ARRIVAL && frame.arrived < 1.);

            return;
        }
    }

    panic!("the upload never arrives");
}
