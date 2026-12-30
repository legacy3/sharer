//! The beginning of a text, for somebody who has to know what goes out.

use std::fmt;

use gpui_kit::SharedString;
use sharer::{presentation::safe_text, upload::UploadPayload};

/// More than a dialog shows at once, so that it can be scrolled.
const MOST_LINES: usize = 60;
/// Longer lines are cut. A file without line breaks would fill the whole excerpt.
const MOST_CHARACTERS: usize = 600;
/// So much of all lines together. The window stands still until every character has its font.
const MOST_IN_ALL: usize = 2_000;

/// Some lines of a text that ends up on a host, safe to display.
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Excerpt {
    text: SharedString,
    lines: usize,
    is_whole: bool,
}

impl Excerpt {
    /// Nothing if this is no text, or if it is not in memory.
    pub(crate) fn of(payload: &UploadPayload) -> Option<Self> {
        let text = payload.text()?;
        let mut shown = Vec::new();
        let mut room = MOST_IN_ALL;
        let mut is_whole = true;

        for line in text.lines() {
            if shown.len() == MOST_LINES || room == 0 {
                shown.push("\u{2026}".to_owned());
                is_whole = false;

                break;
            }

            let (start, is_all) = shorten(line, &mut room);

            shown.push(start);
            is_whole &= is_all;
        }

        Some(Self {
            text: shown.join("\n").into(),
            lines: text.lines().count(),
            is_whole,
        })
    }

    pub(crate) fn text(&self) -> SharedString {
        self.text.clone()
    }

    /// How many lines the whole text has.
    pub(crate) const fn lines(&self) -> usize {
        self.lines
    }

    /// Whether nothing was left out.
    pub(crate) const fn is_whole(&self) -> bool {
        self.is_whole
    }
}

/// Whatever somebody has copied does not belong into a report.
impl fmt::Debug for Excerpt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Excerpt")
            .field("lines", &self.lines)
            .field("is_whole", &self.is_whole)
            .finish_non_exhaustive()
    }
}

/// The beginning of a line, and whether that is all of it. What it needs is taken from `room`.
fn shorten(line: &str, room: &mut usize) -> (String, bool) {
    let mut shown = String::new();

    for (place, character) in line.chars().enumerate() {
        let mut bytes = [0; 4];
        let character = match character {
            // A tab is no harm, but it has no width of its own.
            '\t' => "    ".into(),
            character => safe_text(character.encode_utf8(&mut bytes)),
        };
        let width = character.chars().count();

        // What is written out for a control character is there as a whole or not at all.
        if place == MOST_CHARACTERS || width > *room {
            shown.push('\u{2026}');

            // Nothing from a later line may take the place of what did not fit.
            if width > *room {
                *room = 0;
            }

            return (shown, false);
        }

        *room -= width;
        shown.push_str(&character);
    }

    (shown, true)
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
        assert!(shown.is_whole());
        assert!(!format!("{shown:?}").contains("first"));
    }

    #[test]
    fn a_long_text_is_cut_and_says_so() {
        let many = "x\n".repeat(MOST_LINES + 5);
        let shown = excerpt(&many);

        assert_eq!(shown.lines(), MOST_LINES + 5);
        assert_eq!(shown.text().lines().count(), MOST_LINES + 1);
        assert!(shown.text().ends_with('\u{2026}'));
        assert!(!shown.is_whole());

        let wide = "\u{e4}".repeat(MOST_CHARACTERS + 1);
        let shown = excerpt(&wide);

        assert_eq!(shown.text().chars().count(), MOST_CHARACTERS + 1);
        assert!(!shown.is_whole());
        assert!(excerpt(&wide[2..]).is_whole());
    }

    /// Without the usual fonts for Chinese, every character costs the window time.
    #[test]
    fn all_lines_together_stay_small() {
        const OVERRIDE: &str = "\\u{202e}";

        for (line, shown_as) in [
            ("\u{4f60}\u{597d}\u{1f600}\n", "\u{4f60}\u{597d}\u{1f600}"),
            ("\u{4f60}\t\u{4f60}\n", "\u{4f60}    \u{4f60}"),
            ("\u{202e}\u{202e}\u{202e}\n", OVERRIDE),
        ] {
            // Sixty lines alone would be too many of these.
            let text = line.replace('\n', "").repeat(90) + "\n";
            let text = text.repeat(200);
            let shown = excerpt(&text);
            let words = shown.text();
            let characters = words.chars().filter(|character| *character != '\n').count();

            assert_eq!(shown.lines(), 200);
            assert!(!shown.is_whole());
            assert!(characters <= MOST_IN_ALL + 2, "{characters}");
            assert!(characters > MOST_IN_ALL - OVERRIDE.len());
            assert!(words.starts_with(shown_as));
            assert!(words.ends_with("\u{2026}\n\u{2026}"));

            // The last sign is there as a whole.
            if shown_as == OVERRIDE {
                assert!(
                    words
                        .trim_end_matches(['\n', '\u{2026}'])
                        .ends_with(OVERRIDE)
                );
            }
        }
    }

    #[test]
    fn a_text_that_just_fits_is_there_as_a_whole() {
        let line = "x".repeat(MOST_CHARACTERS);
        let rest = "x".repeat(MOST_IN_ALL - 3 * MOST_CHARACTERS);
        let text = [line.as_str(), &line, &line, &rest].join("\n");
        let shown = excerpt(&text);

        assert_eq!(shown.text(), text.as_str());
        assert!(shown.is_whole());

        for more in ["x", "\nx"] {
            let shown = excerpt(&(text.clone() + more));

            assert!(!shown.is_whole());
            assert!(shown.text().starts_with(&text));
            assert!(shown.text().ends_with('\u{2026}'));
        }
    }

    #[test]
    fn a_picture_has_no_excerpt() {
        let payload =
            UploadPayload::from_bytes(vec![65], "a.png".to_owned(), "image/png".to_owned());

        assert_eq!(Excerpt::of(&payload), None);
    }
}
