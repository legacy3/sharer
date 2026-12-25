//! The settings with a few fixed answers, and the words for each of them.
//!
//! The settings page offers them, and a list of changes names them.

use sharer::config::{
    Appearance, CaptureNameMode, CaptureResolution, RecordingFormat, ResizeQuality, TrayClickAction,
};

pub(super) const APPEARANCES: [(Appearance, &str); 3] = [
    (Appearance::System, "System"),
    (Appearance::Light, "Light"),
    (Appearance::Dark, "Dark"),
];
pub(super) const TRAY_CLICKS: [(TrayClickAction, &str); 6] = [
    (TrayClickAction::Region, "Capture region"),
    (TrayClickAction::Show, "Show ShareR"),
    (TrayClickAction::Screenshot, "Capture full screen"),
    (TrayClickAction::Recording, "Record region"),
    (TrayClickAction::Clipboard, "Upload clipboard"),
    (TrayClickAction::None, "Do nothing"),
];
pub(super) const NAME_MODES: [(CaptureNameMode, &str); 4] = [
    (CaptureNameMode::ActiveWindow, "Window title"),
    (CaptureNameMode::Friendly, "Random words"),
    (CaptureNameMode::Random, "Random characters"),
    (CaptureNameMode::Custom, "Custom name"),
];
pub(super) const FORMATS: [(RecordingFormat, &str); 2] = [
    (RecordingFormat::Webp, "WebP"),
    (RecordingFormat::Mp4, "MP4"),
];
pub(super) const RESOLUTIONS: [(CaptureResolution, &str); 2] = [
    (CaptureResolution::Native, "Full resolution"),
    (CaptureResolution::Logical, "Size on screen"),
];
pub(super) const QUALITIES: [(ResizeQuality, &str); 3] = [
    (ResizeQuality::Fast, "Fast"),
    (ResizeQuality::Balanced, "Balanced"),
    (ResizeQuality::Sharp, "Sharp"),
];

/// How the chosen answer is called.
pub(super) fn word_of<T>(options: &[(T, &'static str)], chosen: &T) -> &'static str
where
    T: PartialEq,
{
    options
        .iter()
        .find(|(option, _)| option == chosen)
        .map_or("", |(_, words)| words)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new action does not compile here until somebody has given it words above.
    const fn words_of_action(action: TrayClickAction) -> &'static str {
        match action {
            TrayClickAction::Region => TRAY_CLICKS[0].1,
            TrayClickAction::Show => TRAY_CLICKS[1].1,
            TrayClickAction::Screenshot => TRAY_CLICKS[2].1,
            TrayClickAction::Recording => TRAY_CLICKS[3].1,
            TrayClickAction::Clipboard => TRAY_CLICKS[4].1,
            TrayClickAction::None => TRAY_CLICKS[5].1,
        }
    }

    /// The same for the ways to name a capture.
    const fn words_of_naming(mode: CaptureNameMode) -> &'static str {
        match mode {
            CaptureNameMode::ActiveWindow => NAME_MODES[0].1,
            CaptureNameMode::Friendly => NAME_MODES[1].1,
            CaptureNameMode::Random => NAME_MODES[2].1,
            CaptureNameMode::Custom => NAME_MODES[3].1,
        }
    }

    #[test]
    fn every_action_and_naming_can_be_chosen() {
        for (action, words) in TRAY_CLICKS {
            assert_eq!(words_of_action(action), words);
            assert_eq!(word_of(&TRAY_CLICKS, &action), words);
        }

        for (mode, words) in NAME_MODES {
            assert_eq!(words_of_naming(mode), words);
            assert_eq!(word_of(&NAME_MODES, &mode), words);
        }
    }
}
