//! What the application looks like. Every decision is made in [`crate::app`].

mod assets;
mod capture;
mod changes;
mod dates;
mod dialogs;
mod history;
mod hosts;
mod legibility;
pub(crate) mod lifetime;
mod messages;
pub(crate) mod motion;
pub(crate) mod number;
mod options;
pub(crate) mod picture;
mod places;
pub(crate) mod selection;
mod settings;
mod setup;
pub(crate) mod slip;
#[cfg(all(test, feature = "driver"))]
mod tests;
mod theme;
pub(crate) mod veil;
mod voice;
mod widgets;
mod window;

pub(crate) mod words;

use gpui_kit::App;

pub(crate) use assets::Assets;
pub(crate) use legibility::{Legibility, follow_system};
pub(crate) use slip::SlipView;
pub(crate) use window::{MainView, tell_of_recording, window_options};

/// Prepare everything that windows need. Call it once before the first one opens.
pub(crate) fn init(cx: &mut App) {
    gpui_kit::component::init(cx);

    // Without the bundled fonts the text looks different, but every word can be read.
    if let Err(error) = assets::load_fonts(cx) {
        let _ = crate::write_error(&mut std::io::stderr().lock(), &error);
    }

    theme::apply(cx.window_appearance().into(), cx);
    follow_system(cx);
    messages::init(cx);
    voice::init(cx);
    veil::init(cx);
    widgets::in_view::init(cx);
    window::bind_keys(cx);
    selection::bind_keys(cx);
}
