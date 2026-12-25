//! Tests of the interface in a headless window.
//!
//! [`harness::TestApp`] opens the real main window over a controller that only records what
//! the platform would have to do. Every page has its own file below this one.

mod capture;
mod dialogs;
mod harness;
mod history;
mod messages;
mod presses;
mod selected;
mod settings;
mod setup;
mod slip;
mod voice;
mod window;
