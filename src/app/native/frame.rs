//! A line around the part of the desktop that is being recorded.
//!
//! It consists of four bars. One large window would lie between the user and the programs.

use num_traits::ToPrimitive as _;

use super::PhysicalBounds;

/// How thick the line is, in logical pixels.
const LINE: u8 = 3;
/// Red, green, and blue of everything that belongs to this computer.
pub(super) const COLOR: [u8; 3] = [0xEB, 0x5A, 0x14];

/// What a display leaves for the line.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    pub display: PhysicalBounds,
    /// Physical pixels per logical pixel.
    pub scale: f32,
    /// Whether recordings leave the line out, so that it may cover what is recorded.
    pub is_left_out: bool,
}

/// The bars that frame a region without covering any of it.
///
/// Where the display ends there is no place for them.
/// If recordings leave them out, they lie on the outermost pixels there.
pub(super) fn bars(region: PhysicalBounds, room: Room) -> Vec<PhysicalBounds> {
    let line = (f32::from(LINE) * room.scale)
        .round()
        .to_u32()
        .unwrap_or_default()
        .max(1);
    let around = region.dilate(line);
    let outside = around
        .within(room.display)
        .filter(|_| room.is_left_out)
        .unwrap_or(around);
    let across = PhysicalBounds {
        height: line,
        ..outside
    };
    let down = PhysicalBounds {
        y: outside.y.saturating_add_unsigned(line),
        width: line,
        height: outside.height.saturating_sub(line.saturating_mul(2)),
        ..outside
    };
    let to_the_end = |start: i32, length: u32| {
        start
            .saturating_add_unsigned(length)
            .saturating_sub_unsigned(line)
    };

    [
        across,
        PhysicalBounds {
            y: to_the_end(outside.y, outside.height),
            ..across
        },
        down,
        PhysicalBounds {
            x: to_the_end(outside.x, outside.width),
            ..down
        },
    ]
    .into_iter()
    .filter_map(|bar| bar.within(room.display))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISPLAY: PhysicalBounds = area(1920, 0, 1920, 1080);

    const fn area(x: i32, y: i32, width: u32, height: u32) -> PhysicalBounds {
        PhysicalBounds {
            x,
            y,
            width,
            height,
        }
    }

    const fn room(scale: f32, is_left_out: bool) -> Room {
        Room {
            display: DISPLAY,
            scale,
            is_left_out,
        }
    }

    #[test]
    fn the_line_lies_around_the_region_and_never_on_it() {
        let region = area(2000, 100, 401, 301);

        for scale in [1., 1.25, 2.] {
            for is_left_out in [false, true] {
                let bars = bars(region, room(scale, is_left_out));

                assert_eq!(bars.len(), 4);
                assert!(bars.iter().all(|bar| bar.within(region).is_none()));

                for (index, bar) in bars.iter().enumerate() {
                    for other in &bars[index + 1..] {
                        assert_eq!(bar.within(*other), None, "the bars do not overlap");
                    }
                }
            }
        }

        assert_eq!(
            bars(region, room(1., false)),
            [
                area(1997, 97, 407, 3),
                area(1997, 401, 407, 3),
                area(1997, 100, 3, 301),
                area(2401, 100, 3, 301),
            ]
        );
    }

    #[test]
    fn a_side_at_the_edge_of_the_display_is_missing_if_it_would_be_recorded() {
        let region = area(1920, 0, 1920, 1040);

        assert_eq!(
            bars(region, room(1., false)),
            [area(1920, 1040, 1920, 3)],
            "nothing lies on another display"
        );
        assert_eq!(bars(DISPLAY, room(1., false)), []);
    }

    #[test]
    fn a_line_that_no_recording_shows_is_always_whole() {
        assert_eq!(
            bars(DISPLAY, room(2., true)),
            [
                area(1920, 0, 1920, 6),
                area(1920, 1074, 1920, 6),
                area(1920, 6, 6, 1068),
                area(3834, 6, 6, 1068),
            ]
        );
    }

    #[test]
    fn a_tiny_region_at_the_edge_still_has_bars_with_an_area() {
        for bar in bars(area(1920, 0, 1, 1), room(3., true)) {
            assert!(bar.width > 0 && bar.height > 0);
        }
    }
}
