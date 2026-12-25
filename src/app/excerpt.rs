//! The beginning of a text, for somebody who has to know what goes out.

use std::fmt;

use gpui_kit::SharedString;
use sharer::{presentation::safe_text, upload::UploadPayload};

/// More than a dialog shows at once, so that it can be scrolled.
const MOST_LINES: usize = 60;
/// Longer lines are cut. A file without line breaks would fill the whole excerpt.
const MOST_CHARACTERS: usize = 600;

/// Some lines of a text that ends up on a host, safe to display.
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Excerpt {
    text: SharedString,
    lines: usize,
}

impl Excerpt {
    /// Nothing if this is no text, or if it is not in memory.
    pub(crate) fn of(payload: &UploadPayload) -> Option<Self> {
        let text = payload.text()?;
        let lines = text.lines().count();
        let mut shown = text
            .lines()
            .take(MOST_LINES)
            .map(shorten)
            .collect::<Vec<_>>();

        if lines > MOST_LINES {
            shown.push("\u{2026}".to_owned());
        }

        Some(Self {
            text: shown.join("\n").into(),
            lines,
        })
    }

    pub(crate) fn text(&self) -> SharedString {
        self.text.clone()
    }

    /// How many lines the whole text has.
    pub(crate) const fn lines(&self) -> usize {
        self.lines
    }
}

/// Whatever somebody has copied does not belong into a report.
impl fmt::Debug for Excerpt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Excerpt")
            .field("lines", &self.lines)
            .finish_non_exhaustive()
    }
}

fn shorten(line: &str) -> String {
    let end = line.char_indices().nth(MOST_CHARACTERS);
    let shown = end.map_or(line, |(end, _)| &line[..end]);
    // A tab is no harm, but it has no width of its own.
    let mut shown = safe_text(&shown.replace('\t', "    ")).into_owned();

    if end.is_some() {
        shown.push('\u{2026}');
    }

    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excerpt(text: &str) -> Excerpt {
        let payload = UploadPayload::from_bytes(
            text.as_bytes().to_vec(),
            "clipboard.txt".to_owned(),
            "text/plain; charset=utf-8".to_owned(),
        );

        Excerpt::of(&payload).unwrap()
    }

    #[test]
    fn a_text_keeps_its_lines_and_loses_what_could_deceive() {
        let shown = excerpt("first\r\n\tsecond\u{202e}\n\nlast");

        assert_eq!(shown.text(), "first\n    second\\u{202e}\n\nlast");
        assert_eq!(shown.lines(), 4);
        assert!(!format!("{shown:?}").contains("first"));
    }

    #[test]
    fn a_long_text_is_cut_and_says_so() {
        let many = "x\n".repeat(MOST_LINES + 5);
        let shown = excerpt(&many);

        assert_eq!(shown.lines(), MOST_LINES + 5);
        assert_eq!(shown.text().lines().count(), MOST_LINES + 1);
        assert!(shown.text().ends_with('\u{2026}'));

        let wide = "\u{e4}".repeat(MOST_CHARACTERS + 1);

        assert_eq!(excerpt(&wide).text().chars().count(), MOST_CHARACTERS + 1);
    }

    #[test]
    fn a_picture_has_no_excerpt() {
        let payload =
            UploadPayload::from_bytes(vec![65], "a.png".to_owned(), "image/png".to_owned());

        assert_eq!(Excerpt::of(&payload), None);
    }
}
