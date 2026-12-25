//! The flag that names the size of a frame, and what it surrounds.

use gpui_kit::{
    App, Bounds, Corners, Font, FontStyle, FontWeight, Hsla, Pixels, ShapedLine, SharedString,
    Size, TextRun, TruncateFrom, Window, point, px, rems, size,
};

use super::layout::Side;
use crate::ui::{
    theme::{self, Tokens, radius},
    widgets::paint::{self, Mark, rect, shape, text},
};

const HEIGHT: Pixels = px(25.);
const PADDING: Pixels = px(9.);
/// Between the size and the name.
const GAP: Pixels = px(10.);
/// Longer names are shortened in the middle, like the names of files.
const LONGEST_NAME: Pixels = px(320.);
/// The mark of a recording in front of its size.
const LIGHT: Pixels = px(8.);

/// The words of a flag, measured.
pub(super) struct Label {
    /// The same for assistive technology.
    pub words: SharedString,
    figure: ShapedLine,
    name: Option<ShapedLine>,
    ink: Hsla,
    is_recording: bool,
}

impl Label {
    pub(super) fn new(
        figure: SharedString,
        name: Option<&SharedString>,
        t: &Tokens,
        window: &Window,
    ) -> Self {
        // Small displays need their width for more than one name.
        let longest = LONGEST_NAME.min(window.viewport_size().width / 2.);
        let words = name.map_or_else(|| figure.clone(), |name| format!("{figure}, {name}").into());
        let name = name.map(|name| shortened(name.clone(), longest, window));

        Self {
            words,
            ..Self::of(figure, name, t.on_fill, window)
        }
    }

    /// Say why this size cannot be taken. The flag is painted in the color of a danger.
    pub(super) fn refused(
        figure: SharedString,
        reason: &SharedString,
        t: &Tokens,
        window: &Window,
    ) -> Self {
        let longest = window.viewport_size().width - px(160.);
        let words = format!("{figure}. {reason}").into();
        let reason = shortened(reason.clone(), longest, window);

        Self {
            words,
            ..Self::of(figure, Some(reason), t.on_danger, window)
        }
    }

    fn of(figure: SharedString, name: Option<SharedString>, ink: Hsla, window: &Window) -> Self {
        let mark = |weight: FontWeight| Mark {
            size: type_size(window),
            weight,
            color: ink,
        };

        Self {
            words: figure.clone(),
            name: name.map(|name| shape(name, mark(FontWeight::MEDIUM), window)),
            figure: shape(figure, mark(FontWeight::SEMIBOLD), window),
            ink,
            is_recording: false,
        }
    }

    /// Put the mark of a recording in front of the size.
    pub(super) const fn recording(mut self, is_recording: bool) -> Self {
        self.is_recording = is_recording;
        self
    }

    pub(super) fn size(&self) -> Size<Pixels> {
        let name = self.name.as_ref().map_or_default(|name| GAP + name.width());

        size(
            PADDING * 2. + self.indent() + self.figure.width() + name,
            HEIGHT,
        )
    }

    /// Paint the flag. Its corners are round where it is not attached to the frame.
    pub(super) fn paint(
        &self,
        area: Bounds<Pixels>,
        side: Side,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (above, below) = match side {
            Side::Above => (radius::FLAG, px(0.)),
            Side::Below => (px(0.), radius::FLAG),
            Side::Loose => (radius::FLAG, radius::FLAG),
        };
        let corners = Corners {
            top_left: above,
            top_right: above,
            bottom_left: below,
            bottom_right: below,
        };
        let start = area.left() + PADDING;

        paint::rounded(area, corners, color, window);

        if self.is_recording {
            let top = window.pixel_snap(area.top() + (HEIGHT - LIGHT) / 2.);

            paint::rounded(
                rect(start, top, LIGHT, LIGHT),
                Corners::all(LIGHT / 2.),
                self.ink,
                window,
            );
        }

        let start = start + self.indent();

        text(&self.figure, point(start, area.top()), HEIGHT, window, cx);

        if let Some(name) = &self.name {
            let start = start + self.figure.width() + GAP;

            text(name, point(start, area.top()), HEIGHT, window, cx);
        }
    }

    const fn indent(&self) -> Pixels {
        if self.is_recording { px(14.) } else { px(0.) }
    }
}

/// Smaller than running text: the flag stands beside a picture that matters more.
fn type_size(window: &Window) -> Pixels {
    rems(0.8125).to_pixels(window.rem_size())
}

fn shortened(name: SharedString, longest: Pixels, window: &Window) -> SharedString {
    let font = Font {
        family: theme::SANS.into(),
        features: theme::tabular(),
        fallbacks: None,
        weight: FontWeight::MEDIUM,
        style: FontStyle::Normal,
    };
    let runs = [TextRun {
        len: name.len(),
        font: font.clone(),
        ..TextRun::default()
    }];

    window
        .text_system()
        .line_wrapper(font, type_size(window))
        .truncate_line(name, longest, "\u{2026}", &runs, TruncateFrom::Middle)
        .0
}
