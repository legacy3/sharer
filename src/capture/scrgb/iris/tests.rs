use std::time::Duration;

use super::Iris;
use crate::capture::scrgb::{HalfFloats, Range};

const WHITE: f32 = 2.5;
const FRAME: Duration = Duration::from_millis(33);

/// White text on black with a video beside it, which is as bright as given.
fn desktop(video: f32) -> HalfFloats {
    HalfFloats::from_fn(20, 10, |x, y| {
        [match x {
            0..2 => WHITE,
            18.. if y < 5 => video * WHITE,
            _ => 0.0,
        }; 3]
    })
}

/// The colors of the text and of the video in the next picture.
fn next(iris: &mut Iris, video: f32) -> [u8; 2] {
    let picture = iris.draw(desktop(video).lines(), FRAME);

    [0, 19].map(|x| picture.get_pixel(x, 0)[0])
}

#[test]
fn an_ordinary_desktop_is_exact_in_every_picture() {
    let mut iris = Iris::new(Range::from_white(WHITE));

    for _ in 0..3 {
        assert_eq!(next(&mut iris, 1.0), [255, 255]);
        assert!(iris.is_settled());
    }
}

#[test]
fn the_first_picture_of_a_video_is_as_good_as_all_others() {
    let mut iris = Iris::new(Range::from_white(WHITE));
    let first = next(&mut iris, 4.0);

    assert!((240..250).contains(&first[0]), "{first:?}");
    assert_eq!(first[1], 255);
    assert!(iris.is_settled());
    assert_eq!(next(&mut iris, 4.0), first);
}

#[test]
fn white_moves_in_small_steps_when_a_video_begins_and_ends() {
    let mut iris = Iris::new(Range::from_white(WHITE));
    let mut white = next(&mut iris, 0.5)[0];
    let mut steps = |video, most| {
        let mut count = 0;

        loop {
            let [next, _] = next(&mut iris, video);

            assert!(next.abs_diff(white) <= most, "{white} {next}");
            white = next;
            count += 1;

            if iris.is_settled() {
                return (white, count);
            }
        }
    };
    let (bright, opening) = steps(8.0, 4);
    let (dark, closing) = steps(0.5, 1);

    assert!((240..250).contains(&bright), "{bright}");
    // Afterwards, everything is as exact as before.
    assert_eq!(dark, 255);
    // About one second, and a few more.
    assert!((10..40).contains(&opening), "{opening}");
    assert!((60..180).contains(&closing), "{closing}");
}
