//! What moves, where it ends, and that it ends.
//!
//! All other tests look at the page without motion.

use std::time::Duration;

use gpui_kit::{
    InputEvent as _, Pixels, ScrollDelta, ScrollEvent, TestAppContext, Window, point, px,
};

use super::{super::harness::TestApp, at, is_selected, many, open};
use crate::app::{desktop::Desktop, picture_file::Picture, state::Page};

/// Time between two frames of a usual screen.
const FRAME: Duration = Duration::from_millis(16);
/// Everything has to be over after so many of them.
const MANY: usize = 200;

/// Let time go on until nobody asks for another frame. Returns what `look` saw in each.
fn play<R>(app: &mut TestApp<'_>, mut look: impl FnMut(&mut TestApp<'_>) -> R) -> Vec<R> {
    let mut seen = Vec::new();

    for _ in 0..MANY {
        app.cx.executor().advance_clock(FRAME);

        let wanted = app.with(Window::simulate_next_frame);

        app.cx.run_until_parked();
        // Only what asked for it is drawn again, as in the application.
        app.with(|window, cx| window.draw(cx).clear(cx));

        if wanted == 0 {
            return seen;
        }

        seen.push(look(app));
    }

    panic!("something moves without an end");
}

/// Open the history with motion, after everything about the page itself is over.
fn open_moving(app: &mut TestApp<'_>, count: i64) -> Vec<i64> {
    let records = many(app, count);
    let ids = open(app, &records);

    app.cx.update(|cx| cx.set_reduce_motion(false));
    app.settle();
    play(app, |_| ());

    ids
}

fn top(app: &mut TestApp<'_>, id: i64) -> Pixels {
    app.find(at("history-row", id)).bounds().top()
}

#[gpui_kit::test]
fn the_place_of_a_removed_record_closes(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = open_moving(&mut app, 4);
    let (removed, below) = (ids[2], ids[1]);
    let (above, before) = (top(&mut app, ids[3]), top(&mut app, below));
    let distance = before - top(&mut app, removed);

    app.click(at("history-row", removed));
    app.click("remove-record");
    play(&mut app, |_| ());
    app.click("confirmation-accept");
    app.answer_history();

    let places = play(&mut app, |app| top(app, below));

    let mut steps = places.clone();

    steps.dedup();
    assert!(steps.len() > 5, "it takes a moment: {places:?}");
    assert!(
        places.is_sorted_by(|one, next| next <= one),
        "nothing turns back: {places:?}"
    );
    assert!(places.iter().all(|place| *place <= before));
    assert_eq!(top(&mut app, below), before - distance);
    assert_eq!(top(&mut app, ids[3]), above, "what is above stays");
    assert!(is_selected(&mut app, below));

    // The clock goes on, and nobody draws because of it.
    app.cx.executor().advance_clock(Duration::from_secs(5));
    assert_eq!(play(&mut app, |_| ()).len(), 0);
}

#[gpui_kit::test]
fn pictures_travel_between_the_two_views_and_arrive(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = open_moving(&mut app, 4);

    app.change(|desktop| {
        for id in &ids {
            desktop
                .state
                .history
                .thumbnails
                .insert(*id, Picture::sample(640, 400));
        }
    });
    play(&mut app, |_| ());
    app.click(at("history-row", ids[1]));
    play(&mut app, |_| ());

    for (view, is_wider) in [("Grid", false), ("List", true)] {
        app.click_label(view);

        let frames = play(&mut app, |_| ()).len();
        let width = app.find(at("history-row", ids[1])).bounds().size.width;

        assert!((5..40).contains(&frames), "{view}: {frames}");
        assert!(is_selected(&mut app, ids[1]));
        assert_eq!(width > px(500.), is_wider, "{view}: {width:?}");
    }
}

#[gpui_kit::test]
fn the_picture_comes_back_from_the_capture_page(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = open_moving(&mut app, 3);

    app.click(at("history-row", ids[1]));
    app.change(|desktop| {
        desktop
            .state
            .history
            .thumbnails
            .insert(ids[1], Picture::sample(640, 400));
    });
    play(&mut app, |_| ());

    app.press("enter");
    assert_eq!(app.state(|state| state.page), Page::Capture);
    play(&mut app, |_| ());

    app.change(|desktop| desktop.show_page(Page::History));
    play(&mut app, |_| ());
    assert!(is_selected(&mut app, ids[1]));

    // Going to and fro before anything has arrived leaves nothing behind.
    for _ in 0..3 {
        app.press("enter");
        app.change(|desktop| desktop.show_page(Page::History));
    }

    play(&mut app, |_| ());
    assert_eq!(play(&mut app, |_| ()).len(), 0);
    assert!(is_selected(&mut app, ids[1]));
}

#[gpui_kit::test]
fn an_upload_that_arrives_is_marked_for_a_moment(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = open_moving(&mut app, 3);

    // The worker has stored the link, and the page is read again.
    app.test
        .publish(ids[1], "https://files.example/capture-1.png");
    app.change(Desktop::retry_history);
    app.answer_history();

    let frames = play(&mut app, |_| ()).len();

    assert!((60..140).contains(&frames), "{frames}");
    assert_eq!(play(&mut app, |_| ()).len(), 0);
}

#[gpui_kit::test]
fn a_picture_that_took_a_while_fades_in(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = open_moving(&mut app, 3);

    // Nobody looks at this record, so only its row can move.
    app.change(|desktop| {
        desktop
            .state
            .history
            .thumbnails
            .insert(ids[0], Picture::sample(640, 400));
    });

    let frames = play(&mut app, |_| ()).len();

    assert!((5..40).contains(&frames), "{frames}");
}

#[gpui_kit::test]
fn the_wheel_moves_the_list_without_a_jump(cx: &mut TestAppContext) {
    let mut app = TestApp::open(cx);
    let ids = open_moving(&mut app, 25);
    let last = ids[24];
    let turn = |app: &mut TestApp<'_>, lines: f32| {
        let area = app.find("history-list").bounds();
        let notch = ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Lines(point(0., lines)),
            ..ScrollEvent::default()
        };

        app.with(|window, cx| window.dispatch_event(notch.to_platform_input(), cx));
    };
    let start = top(&mut app, last);

    turn(&mut app, -3.);

    // The scroll bar stays a little longer.
    let mut places = play(&mut app, |app| top(app, last));
    let end = *places.last().unwrap();

    places.dedup();

    assert!((8..20).contains(&places.len()), "{places:?}");
    assert!(places.is_sorted_by(|one, next| next <= one), "{places:?}");
    assert!(places[0] > start - px(20.), "no jump: {places:?}");
    assert!(end < start - px(40.), "as far as before: {places:?}");

    // Whoever wants no motion is there at once.
    app.cx.update(|cx| cx.set_reduce_motion(true));
    turn(&mut app, 3.);
    app.settle();
    assert_eq!(top(&mut app, last), start);
}
