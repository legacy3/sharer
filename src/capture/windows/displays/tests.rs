use super::{active_paths, high_range, source_name, white_level};
use crate::capture::scrgb::Range;

/// The names have to be those of `xcap` and `windows_capture`, or no display counts as HDR.
/// A machine without a display has no paths and proves nothing.
#[test]
fn windows_answers_the_questions_about_its_displays() {
    for path in active_paths().unwrap_or_default() {
        let name = source_name(&path).unwrap();

        assert!(name.starts_with(r"\\.\DISPLAY"), "{name}");
        assert!(
            Range::reported(white_level(&path), 0.0).white > 0.0,
            "{name}"
        );
    }

    for display in high_range() {
        assert!(display.device.starts_with(r"\\.\DISPLAY"), "{display:?}");
        assert!(display.range.white > 0.0, "{display:?}");
        assert!(display.range.brightest > display.range.white, "{display:?}");
    }
}
