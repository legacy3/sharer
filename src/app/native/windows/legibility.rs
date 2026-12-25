//! The text size and the contrast theme from the accessibility settings of Windows.

use gpui_kit::{App, component::ThemeMode};
use windows::{
    UI::ViewManagement::UISettings,
    Win32::{
        Graphics::Gdi::{COLOR_WINDOW, GetSysColor},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::{
                SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
            },
        },
    },
    core::Result,
};

use crate::ui::Legibility;

/// Half of what [`brightness`] gives for white.
const HALF: u32 = 1275;

/// An old Windows that does not know a setting has nothing to say about it.
pub(in crate::app) fn legibility(_cx: &App) -> Legibility {
    let is_high_contrast = has_contrast_theme().unwrap_or(false);

    Legibility {
        text: text_scale().unwrap_or(1.),
        is_high_contrast,
        contrast_mode: is_high_contrast.then(contrast_mode),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "Windows offers factors between 1 and 2.25"
)]
fn text_scale() -> Result<f32> {
    Ok(UISettings::new()?.TextScaleFactor()? as f32)
}

/// `AccessibilitySettings` would be simpler, but it is made for programs from the store.
#[expect(
    unsafe_code,
    reason = "Windows tells this only through a structure of its own"
)]
fn has_contrast_theme() -> Result<bool> {
    let mut answer = HIGHCONTRASTW {
        cbSize: u32::try_from(size_of::<HIGHCONTRASTW>())?,
        ..HIGHCONTRASTW::default()
    };

    // SAFETY: the structure tells its size, and it is there until the call returns.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            answer.cbSize,
            Some((&raw mut answer).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
        )?;
    }

    Ok(answer.dwFlags.contains(HCF_HIGHCONTRASTON))
}

/// The ground of the windows tells whether the theme is a dark one.
#[expect(unsafe_code, reason = "the call has no conditions at all")]
fn contrast_mode() -> ThemeMode {
    // SAFETY: this only reads one of the colors of the system.
    let ground = unsafe { GetSysColor(COLOR_WINDOW) };

    if brightness(ground) < HALF {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    }
}

/// Green counts most for the eye, and blue least. Windows stores red in the lowest byte.
fn brightness(color: u32) -> u32 {
    let [red, green, blue, _] = color.to_le_bytes();

    u32::from(red) * 3 + u32::from(green) * 6 + u32::from(blue)
}
