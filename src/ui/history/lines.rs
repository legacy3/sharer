//! Where everything stands in the list and in the picture view.
//!
//! All heights are known before anything is drawn.
//! So only the visible lines are built, and the scroll bar never changes its mind.

use std::{cmp::Ordering, ops::Range};

use gpui_kit::{App, Pixels, SharedString, Size, component::ActiveTheme as _, px, size};

use super::record::Group;
use crate::ui::{number::float, theme::Palette as _};

/// Height of a row with the space to the next one.
pub(super) const ROW: Pixels = px(52.);
/// Height of a heading, also of the one that stays at the top.
pub(super) const DAY: Pixels = px(34.);
/// Room for the last tick of the ruler.
const END: Pixels = px(28.);
/// Space between the edge of the view and what is scrolled into it.
const MARGIN: Pixels = px(8.);

/// Surface around a picture that shows the selection.
pub(super) const FRAME: Pixels = px(6.);
/// The line below a picture.
pub(super) const CAPTION: Pixels = px(26.);
/// Space between two surfaces.
pub(super) const GAP: Pixels = px(4.);
/// Space between the pictures of two days on one shelf.
const BETWEEN_DAYS: Pixels = px(20.);
/// About the width of a letter in the name of a day.
const LETTER: f32 = 7.6;
/// Height of the pictures in a small and in a large window.
const PICTURE: Range<f32> = 136.0..190.;
/// This many usual heights fill the width of a view between the two.
const SHARE: f32 = 7.5;
/// Pictures may grow by this factor to fill their shelf.
const GROWTH: f32 = 1.3;
/// They may become smaller by this factor, so that one more fits.
const SHRINK: f32 = 0.82;
/// How much a shelf that ends early counts against one whose pictures have another height.
const RAGGED: f32 = 0.2;
/// The same for pictures that are too small or too large.
const UNFIT: f32 = 10.;
/// Every width is rounded, and all together can be off by this much.
const ROUNDED: Pixels = px(12.);
/// Width to height of the tile for a file without a picture.
const TILE: f32 = 1.4;

/// What depends on the size of the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sizes {
    row: Pixels,
    day: Pixels,
    caption: Pixels,
    letter: f32,
}

impl Sizes {
    pub(super) fn now(cx: &App) -> Self {
        Self {
            row: cx.grown(ROW),
            day: cx.grown(DAY),
            caption: cx.grown(CAPTION),
            letter: LETTER * (cx.theme().font_size / px(16.)),
        }
    }
}

/// The sizes without a wish for larger text.
impl Default for Sizes {
    fn default() -> Self {
        Self {
            row: ROW,
            day: DAY,
            caption: CAPTION,
            letter: LETTER,
        }
    }
}

/// One record on a line. In the list it takes the whole line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Card {
    /// Position in the records of the page.
    pub index: usize,
    pub left: Pixels,
    /// Extent of the picture alone. The list does not need it.
    pub picture: Size<Pixels>,
}

impl Card {
    fn center(&self) -> Pixels {
        self.left + self.picture.width / 2.
    }
}

/// The name of a group above its records.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Heading {
    pub label: SharedString,
    pub left: Pixels,
    /// Room until the next one on the same line. The last one has all the rest.
    pub width: Option<Pixels>,
}

/// What a line holds.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    /// The headings of the groups that begin below.
    Days(Vec<Heading>),
    Records(Vec<Card>),
    /// The place of a removed record, which is closing.
    Gap(usize),
    /// The ruler ends here.
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub top: Pixels,
    pub height: Pixels,
    pub kind: Kind,
}

impl Line {
    /// The record of a line in the list, or the first one of a shelf.
    pub(super) fn record(&self) -> Option<usize> {
        self.cards().first().map(|card| card.index)
    }

    fn bottom(&self) -> Pixels {
        self.top + self.height
    }

    fn cards(&self) -> &[Card] {
        match &self.kind {
            Kind::Records(cards) => cards,
            Kind::Days(_) | Kind::Gap(_) | Kind::End => &[],
        }
    }

    fn holds(&self, record: usize) -> bool {
        self.cards().iter().any(|card| card.index == record)
    }
}

/// A place in the list that closes because its record was removed.
#[derive(Clone, Copy, Debug)]
pub(super) struct Closing {
    /// The record that follows it now.
    pub before: usize,
    /// Whether it was the end of the group above.
    pub is_above_heading: bool,
    pub height: Pixels,
}

/// Which way the selection goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Step {
    Previous,
    Next,
    Up,
    Down,
    /// About as far as one can see.
    PageUp,
    PageDown,
    First,
    Last,
}

/// All lines of the page from top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Layout {
    pub lines: Vec<Line>,
    pub height: Pixels,
    sizes: Sizes,
}

impl Layout {
    fn new(sizes: Sizes) -> Self {
        Self {
            sizes,
            ..Self::default()
        }
    }

    /// One row for each record.
    pub(super) fn list(groups: &[Group], closing: &[Closing], sizes: Sizes) -> Self {
        let mut layout = Self::new(sizes);

        for group in groups {
            let start = group.records.start;
            let heading = Heading {
                label: group.label.clone(),
                left: px(0.),
                width: None,
            };

            layout.close(closing, |gap| gap.is_above_heading && gap.before == start);
            layout.add(Kind::Days(vec![heading]), sizes.day);

            for index in group.records.clone() {
                layout.close(closing, |gap| {
                    gap.before == index && !(gap.is_above_heading && index == start)
                });
                layout.add(
                    Kind::Records(vec![Card {
                        index,
                        left: px(0.),
                        picture: size(px(0.), sizes.row),
                    }]),
                    sizes.row,
                );
            }
        }

        let end = groups.last().map_or(0, |group| group.records.end);

        layout.close(closing, |gap| gap.before >= end);
        layout.add(Kind::End, END);

        layout
    }

    /// Pictures side by side in shelves that fill `width`.
    ///
    /// Days with few pictures share a shelf, so that a wide window is not left empty.
    /// `extents` holds the dimensions of the picture of every record, if it has one.
    pub(super) fn pictures(
        groups: &[Group],
        extents: &[Option<(u32, u32)>],
        width: Pixels,
        sizes: Sizes,
    ) -> Self {
        let ratios = extents.iter().copied().map(ratio).collect::<Vec<_>>();
        let width = width / px(1.);
        let mut layout = Self::new(sizes);
        let mut rest = groups;

        while let Some((first, others)) = rest.split_first() {
            let (days, later) = neighbors(rest, &ratios, width, sizes.letter)
                .and_then(|count| rest.split_at_checked(count))
                .unwrap_or((std::slice::from_ref(first), others));

            if let Some((height, days)) = shared_shelf(days, &ratios, width, sizes.letter) {
                layout.add(Kind::Days(headings(&days)), sizes.day);
                layout.shelve(&days, &ratios, height, width);
            } else {
                let day = Day {
                    left: px(0.),
                    ..Day::new(first, sizes.letter)
                };

                layout.add(Kind::Days(headings(&[day])), sizes.day);

                for shelf in shelves(&ratios, first.records.clone(), width) {
                    let day = Day::of(shelf.records);

                    layout.shelve(&[day], &ratios, shelf.height, width);
                }
            }

            rest = later;
        }

        layout.add(Kind::End, END);

        layout
    }

    /// The line with this record.
    pub(super) fn line_of(&self, record: usize) -> Option<&Line> {
        self.lines.iter().find(|line| line.holds(record))
    }

    /// The record whose line is at this height.
    pub(super) fn record_at(&self, height: Pixels) -> Option<usize> {
        self.lines
            .iter()
            .find(|line| line.top <= height && height < line.bottom())
            .and_then(Line::record)
    }

    /// The lines that can be seen, and the one with the selected record.
    ///
    /// That one holds the focus, so it has to exist wherever the list is scrolled to.
    pub(super) fn drawn(
        &self,
        seen: Range<Pixels>,
        selected: Option<usize>,
    ) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(move |line| {
            let is_seen = line.bottom() >= seen.start && line.top <= seen.end;

            is_seen || selected.is_some_and(|record| line.holds(record))
        })
    }

    /// The headings for the top, and how far the next ones have pushed them out.
    pub(super) fn heading_at(&self, offset: Pixels) -> Option<(&[Heading], Pixels)> {
        let mut current = None;
        let mut push = px(0.);

        for line in &self.lines {
            let Kind::Days(headings) = &line.kind else {
                continue;
            };

            if line.top <= offset {
                current = Some(headings.as_slice());
            } else {
                push = (line.top - offset - self.sizes.day).min(px(0.));

                break;
            }
        }

        current.map(|headings| (headings, push))
    }

    /// The scroll position that shows this record, as close to `offset` as possible.
    pub(super) fn reveal(&self, record: usize, offset: Pixels, view: Pixels) -> Pixels {
        let Some(line) = self.line_of(record) else {
            return offset;
        };
        let highest = line.top - self.sizes.day;
        let lowest = line.bottom() + MARGIN - view;

        // In a very low view the beginning of the line counts.
        offset.max(lowest).min(highest).max(px(0.))
    }

    /// The record that `step` leads to from `record`.
    pub(super) fn step(&self, record: usize, step: Step, view: Pixels) -> Option<usize> {
        let mut records = self.lines.iter().flat_map(Line::cards).map(|it| it.index);

        match step {
            Step::Previous => record.checked_sub(1),

            Step::Next => records.find(|index| *index == record + 1),

            Step::First => records.next(),

            Step::Last => records.next_back(),

            Step::Up | Step::Down | Step::PageUp | Step::PageDown => {
                self.vertical_step(record, step, view)
            }
        }
    }

    fn add(&mut self, kind: Kind, height: Pixels) {
        self.lines.push(Line {
            top: self.height,
            height,
            kind,
        });
        self.height += height;
    }

    /// Add a shelf with pictures of this height. A full one ends exactly at `width`.
    fn shelve(&mut self, days: &[Day], ratios: &[f32], height: f32, width: f32) {
        let mut cards = stand(days, ratios, height);

        if let Some(last) = cards.last_mut() {
            let missing = px(width) - (last.left + last.picture.width + FRAME * 2.);

            // Every width was rounded, and the last one makes up for it.
            if missing.abs() < ROUNDED {
                last.picture.width += missing;
            }
        }

        self.add(
            Kind::Records(cards),
            px(height.floor()) + self.sizes.caption + FRAME * 2. + GAP,
        );
    }

    fn close(&mut self, closing: &[Closing], is_here: impl Fn(&Closing) -> bool) {
        for (position, gap) in closing.iter().enumerate() {
            if is_here(gap) {
                self.add(Kind::Gap(position), gap.height);
            }
        }
    }

    fn vertical_step(&self, record: usize, step: Step, view: Pixels) -> Option<usize> {
        let line = self.line_of(record)?;
        let card = line.cards().iter().find(|card| card.index == record)?;
        let distance = (view - self.sizes.day - line.height).max(line.height);
        let mut above = self
            .lines
            .iter()
            .rev()
            .filter(|it| it.top < line.top && !it.cards().is_empty());
        let mut below = self
            .lines
            .iter()
            .filter(|it| it.top > line.top && !it.cards().is_empty());
        let target = match step {
            Step::Up => above.next(),
            Step::Down => below.next(),
            Step::PageUp => above.take_while(|it| line.top - it.top <= distance).last(),
            Step::PageDown => below.take_while(|it| it.top - line.top <= distance).last(),
            Step::Previous | Step::Next | Step::First | Step::Last => None,
        }?;

        target
            .cards()
            .iter()
            .min_by(|one, other| nearer(card.center(), one, other))
            .map(|card| card.index)
    }
}

fn nearer(center: Pixels, one: &Card, other: &Card) -> Ordering {
    let distance = |card: &Card| (card.center() - center).abs() / px(1.);

    distance(one).total_cmp(&distance(other))
}

/// The pictures of one day on a shelf.
#[derive(Clone, Debug, PartialEq)]
struct Day {
    records: Range<usize>,
    label: SharedString,
    /// About the width of the name.
    name: f32,
    left: Pixels,
}

impl Day {
    fn new(group: &Group, letter: f32) -> Self {
        Self {
            records: group.records.clone(),
            label: group.label.clone(),
            name: float(group.label.chars().count()) * letter,
            left: px(0.),
        }
    }

    /// Pictures whose heading stands further up.
    fn of(records: Range<usize>) -> Self {
        Self {
            records,
            label: SharedString::default(),
            name: 0.,
            left: px(0.),
        }
    }

    /// Width of the pictures at this height, or of the name if it is longer.
    fn width(&self, ratios: &[f32], height: f32) -> f32 {
        (sum(ratios, &self.records) * height + fixed(&self.records)).max(self.name)
    }
}

/// Neighbors in the picture view with the height that they share.
#[derive(Clone, Debug, PartialEq)]
struct Shelf {
    records: Range<usize>,
    height: f32,
}

/// Width to height. Extreme pictures are cut, so that they neither tower nor stretch.
///
/// A small one lies on a tile, because it would be blurred if it was enlarged.
fn ratio(extent: Option<(u32, u32)>) -> f32 {
    extent
        .map(|(width, height)| (float(width.max(1)), float(height.max(1))))
        .filter(|(width, height)| *width > PICTURE.start * TILE || *height > PICTURE.start)
        .map_or(TILE, |(width, height)| (width / height).clamp(0.75, 2.4))
}

/// Pictures come as close to this height as a full shelf allows.
fn usual_height(width: f32) -> f32 {
    (width / SHARE).clamp(PICTURE.start, PICTURE.end)
}

fn sum(ratios: &[f32], records: &Range<usize>) -> f32 {
    ratios.get(records.clone()).into_iter().flatten().sum()
}

/// Width of the surfaces and spaces on a shelf, without the pictures.
fn fixed(records: &Range<usize>) -> f32 {
    let count = float(records.len());

    (count * 2.).mul_add(FRAME / px(1.), (count - 1.) * (GAP / px(1.)))
}

/// The height at which these pictures fill the width exactly.
fn full_height(ratios: &[f32], records: &Range<usize>, width: f32) -> f32 {
    (width - fixed(records)) / sum(ratios, records).max(0.1)
}

/// How many days fit side by side, if there are at least two.
fn neighbors(groups: &[Group], ratios: &[f32], width: f32, letter: f32) -> Option<usize> {
    (2..=groups.len())
        .take_while(|count| {
            groups
                .get(..*count)
                .is_some_and(|groups| shared_shelf(groups, ratios, width, letter).is_some())
        })
        .last()
}

/// Put several days side by side, each below its own name.
///
/// Returns the height of the pictures, or nothing if they do not fit.
fn shared_shelf(
    groups: &[Group],
    ratios: &[f32],
    width: f32,
    letter: f32,
) -> Option<(f32, Vec<Day>)> {
    /// Halving the range so often leaves far less than a pixel.
    const STEPS: usize = 12;

    if groups.len() < 2 {
        return None;
    }

    let mut days = groups
        .iter()
        .map(|group| Day::new(group, letter))
        .collect::<Vec<_>>();
    let between = float(days.len() - 1) * (BETWEEN_DAYS / px(1.));
    let total = |height: f32| {
        days.iter()
            .map(|day| day.width(ratios, height))
            .sum::<f32>()
            + between
    };
    let usual = usual_height(width);
    let (mut low, mut high) = (usual * SHRINK, usual * GROWTH);

    if total(low) > width {
        return None;
    }

    let height = if total(high) < width {
        usual
    } else {
        for _ in 0..STEPS {
            let middle = f32::midpoint(low, high);

            if total(middle) > width {
                high = middle;
            } else {
                low = middle;
            }
        }

        low
    };
    let mut left = 0.;

    for day in &mut days {
        day.left = px(left);
        left += day.width(ratios, height).round() + BETWEEN_DAYS / px(1.);
    }

    Some((height, days))
}

/// The names of the days on one line, each above its first picture.
fn headings(days: &[Day]) -> Vec<Heading> {
    let ends = days.iter().skip(1).map(|day| Some(day.left)).chain([None]);

    days.iter()
        .zip(ends)
        .map(|(day, end)| Heading {
            label: day.label.clone(),
            left: day.left,
            width: end.map(|end| end - day.left - px(8.)),
        })
        .collect()
}

/// Share the pictures of a day out to shelves.
///
/// All ways to do it are compared, because the first full shelf can leave one picture alone.
fn shelves(ratios: &[f32], records: Range<usize>, width: f32) -> Vec<Shelf> {
    let usual = usual_height(width);
    let end = records.end;
    // The best way from each record to the end: what it costs, and where its first shelf ends.
    let mut ways = vec![(0_f32, end); records.len() + 1];

    for start in records.clone().rev() {
        let best = (start + 1..=end)
            .map(|next| {
                let height = full_height(ratios, &(start..next), width);
                let later = ways.get(next - records.start).map_or(0., |(cost, _)| *cost);

                (cost(height / usual, next == end) + later, next)
            })
            .min_by(|(one, _), (other, _)| one.total_cmp(other));

        if let (Some(way), Some(best)) = (ways.get_mut(start - records.start), best) {
            *way = best;
        }
    }

    let mut shelves = Vec::new();
    let mut start = records.start;

    while start < end {
        let next = ways
            .get(start - records.start)
            .map_or(end, |(_, next)| *next);
        let height = full_height(ratios, &(start..next), width);

        shelves.push(Shelf {
            records: start..next,
            height: if height <= usual * GROWTH {
                height
            } else {
                usual
            },
        });
        start = next;
    }

    shelves
}

/// What speaks against a shelf whose pictures have this share of the usual height.
fn cost(share: f32, is_last: bool) -> f32 {
    let distance = (share - 1.) * (share - 1.);

    if share < SHRINK {
        UNFIT + distance
    } else if share <= GROWTH {
        distance
    } else if is_last {
        RAGGED
    } else {
        UNFIT
    }
}

/// Put the pictures of a shelf side by side. Heights are whole pixels, so captions line up.
fn stand(days: &[Day], ratios: &[f32], height: f32) -> Vec<Card> {
    days.iter()
        .flat_map(|day| {
            let ratios = ratios.get(day.records.clone()).into_iter().flatten();

            day.records
                .clone()
                .zip(ratios)
                .scan(day.left, move |left, (index, ratio)| {
                    let picture = size(px((ratio * height).round()), px(height.floor()));
                    let card = Card {
                        index,
                        left: *left,
                        picture,
                    };

                    *left += picture.width + FRAME * 2. + GAP;
                    Some(card)
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(sizes: &[usize]) -> Vec<Group> {
        let mut start = 0;

        sizes
            .iter()
            .map(|size| {
                start += size;

                Group {
                    label: format!("{size}").into(),
                    records: start - size..start,
                }
            })
            .collect()
    }

    #[test]
    fn the_heading_of_the_next_day_pushes_the_one_before_it_out() {
        let layout = Layout::list(&groups(&[2, 3]), &[], Sizes::default());
        let second = DAY + ROW * 2.;

        assert_eq!(layout.height, second + DAY + ROW * 3. + END);

        let top = |offset| {
            let (headings, push) = layout.heading_at(offset).unwrap();

            (headings.first().unwrap().label.clone(), push)
        };

        assert_eq!(top(px(0.)), ("2".into(), px(0.)));
        assert_eq!(top(second - px(10.)), ("2".into(), px(10.) - DAY));
        assert_eq!(top(second), ("3".into(), px(0.)));
    }

    #[test]
    fn larger_text_moves_the_lines_apart() {
        let sizes = Sizes {
            row: ROW * 2.,
            ..Sizes::default()
        };
        let layout = Layout::list(&groups(&[2, 3]), &[], sizes);

        assert_eq!(layout.line_of(2).unwrap().top, DAY * 2. + ROW * 4.);
    }

    #[test]
    fn a_record_is_scrolled_into_view_below_the_heading() {
        let layout = Layout::list(&groups(&[20]), &[], Sizes::default());
        let view = px(300.);
        let top = |record: usize| layout.line_of(record).unwrap().top;

        assert_eq!(layout.reveal(0, px(500.), view), px(0.));
        assert_eq!(layout.reveal(3, px(0.), view), px(0.));
        assert_eq!(
            layout.reveal(10, px(0.), view),
            top(10) + ROW + MARGIN - view
        );
        assert_eq!(layout.reveal(4, px(700.), view), top(4) - DAY);
    }

    #[test]
    fn the_keyboard_stops_at_both_ends() {
        let layout = Layout::list(&groups(&[2, 8]), &[], Sizes::default());
        let view = DAY + ROW * 4.;
        let step = |record, step| layout.step(record, step, view);

        assert_eq!(step(1, Step::Down), Some(2));
        assert_eq!(step(2, Step::Up), Some(1));
        assert_eq!(step(0, Step::Up), None);
        assert_eq!(step(9, Step::Next), None);
        assert_eq!(step(4, Step::PageDown), Some(7));
        assert_eq!(step(4, Step::First), Some(0));
        assert_eq!(step(4, Step::Last), Some(9));
    }

    #[test]
    fn only_what_is_seen_is_drawn_and_the_selected_row() {
        let layout = Layout::list(&groups(&[25]), &[], Sizes::default());
        let drawn = layout
            .drawn(px(0.)..px(120.), Some(20))
            .flat_map(|line| line.cards().iter().map(|card| card.index))
            .collect::<Vec<_>>();

        assert_eq!(drawn, [0, 1, 20]);
    }

    #[test]
    fn a_removed_record_leaves_a_gap_where_it_was() {
        let gap = Closing {
            before: 2,
            is_above_heading: true,
            height: px(20.),
        };
        let layout = Layout::list(&groups(&[2, 1]), &[gap], Sizes::default());
        let kinds = layout.lines.iter().map(|line| &line.kind);
        let position = kinds.clone().position(|kind| *kind == Kind::Gap(0));

        assert_eq!(position, Some(3));
        assert!(matches!(kinds.clone().nth(4), Some(Kind::Days(_))));
    }

    /// Where the surfaces of a line end on the right.
    fn right_edge(line: &Line) -> Pixels {
        line.cards()
            .iter()
            .map(|card| card.left + card.picture.width + FRAME * 2.)
            .fold(px(0.), Pixels::max)
    }

    fn picture_lines(layout: &Layout) -> Vec<&Line> {
        layout
            .lines
            .iter()
            .filter(|line| !line.cards().is_empty())
            .collect()
    }

    #[test]
    fn full_shelves_end_at_the_same_edge() {
        let extents = [
            (1600, 1000),
            (1600, 1000),
            (800, 1000),
            (1400, 1000),
            (2400, 1000),
            (750, 1000),
            (1500, 1000),
            (1600, 1000),
            (1000, 1000),
        ]
        .map(Some);

        for width in [600., 700., 1000., 1300.] {
            let layout = Layout::pictures(&groups(&[9]), &extents, px(width), Sizes::default());
            let lines = picture_lines(&layout);
            let covered = lines
                .iter()
                .flat_map(|line| line.cards())
                .map(|card| card.index)
                .collect::<Vec<_>>();

            assert_eq!(covered, (0..9).collect::<Vec<_>>());

            let usual = usual_height(width);

            for line in lines.iter().rev().skip(1) {
                let height = line.cards().first().unwrap().picture.height / px(1.);

                assert_eq!(right_edge(line), px(width));
                assert!(
                    (usual * SHRINK - 1.0..=usual * GROWTH).contains(&height),
                    "{height} at {width}"
                );
            }
        }
    }

    #[test]
    fn the_last_shelf_grows_when_that_fills_it() {
        let wide = [Some((1600, 1000)); 4];
        // Four pictures of the usual height leave a tenth of this width free.
        let width = usual_height(1300.).mul_add(1.6 * 4. * 1.1, fixed(&(0..4)));
        let layout = Layout::pictures(&groups(&[4]), &wide, px(width), Sizes::default());
        let lines = picture_lines(&layout);

        assert_eq!(lines.len(), 1);
        assert_eq!(right_edge(lines[0]), px(width));
    }

    #[test]
    fn a_picture_alone_keeps_the_usual_height() {
        let wide = [Some((1600, 1000))];
        let layout = Layout::pictures(&groups(&[1]), &wide, px(1300.), Sizes::default());
        let line = picture_lines(&layout)[0];

        assert_eq!(
            line.cards()[0].picture.height,
            px(usual_height(1300.).floor())
        );
    }

    #[test]
    fn days_with_few_pictures_stand_side_by_side() {
        let extents = [Some((1600, 1000)); 12];
        let layout = Layout::pictures(&groups(&[1, 2, 9]), &extents, px(1300.), Sizes::default());
        let Kind::Days(days) = &layout.lines[0].kind else {
            panic!("the first line has the names of the days");
        };

        assert_eq!(days.len(), 2);
        assert_eq!(layout.lines[1].cards().len(), 3);
        // Each name stands above the first picture of its day.
        assert_eq!(days[1].left, layout.lines[1].cards()[1].left);
        assert!(days[0].width.unwrap() < days[1].left);
        assert!(right_edge(&layout.lines[1]) <= px(1300.));
        assert!(matches!(&layout.lines[2].kind, Kind::Days(days) if days.len() == 1));
        assert_eq!(layout.step(0, Step::Next, px(400.)), Some(1));
        assert!(layout.step(0, Step::Down, px(400.)) >= Some(3));
    }

    #[test]
    fn a_long_name_keeps_its_distance_to_the_next_day() {
        let mut groups = groups(&[1, 1]);

        groups[0].label = "Wednesday, Oct 21".into();

        let extents = [Some((100, 1000)), Some((1600, 1000))];
        let layout = Layout::pictures(&groups, &extents, px(700.), Sizes::default());
        let second = layout.lines[1].cards()[1].left;

        assert!(second > px(17. * LETTER));
    }

    #[test]
    fn a_small_picture_has_the_tile_of_a_file() {
        assert!((ratio(Some((48, 48))) - TILE).abs() < 0.01);
        assert!((ratio(Some((180, 64))) - TILE).abs() < 0.01);
        assert!((ratio(Some((160, 200))) - 0.8).abs() < 0.01);
        assert!((ratio(Some((1500, 180))) - 2.4).abs() < 0.01);
    }

    #[test]
    fn down_leads_to_the_picture_below() {
        let extents = vec![Some((1600, 1000)); 8];
        let layout = Layout::pictures(&groups(&[8]), &extents, px(720.), Sizes::default());
        let first = layout.lines.get(1).unwrap().cards().len();

        assert!(first < 8);
        assert_eq!(layout.step(0, Step::Down, px(400.)), Some(first));
        assert_eq!(layout.step(first, Step::Up, px(400.)), Some(0));
        assert_eq!(layout.step(0, Step::Next, px(400.)), Some(1));
    }
}
