//! Building blocks that more than one page uses.
//!
//! A page asks here first. Every widget says in its first lines when to use it.

use gpui_kit::{Div, Stateful, base::ObservedElement};

pub(crate) mod actions;
pub(crate) mod answers;
pub(crate) mod bar;
pub(crate) mod bench;
pub(crate) mod commands;
pub(crate) mod crosshair;
pub(crate) mod destination;
pub(crate) mod details;
pub(crate) mod drag_out;
pub(crate) mod empty;
pub(crate) mod field;
pub(crate) mod focus;
pub(crate) mod heading;
pub(crate) mod in_view;
pub(crate) mod keycaps;
pub(crate) mod keys;
pub(crate) mod loupe;
pub(crate) mod menu;
mod menu_button;
mod menu_layer;
pub(crate) mod note;
pub(crate) mod paint;
pub(crate) mod picker;
pub(crate) mod place;
pub(crate) mod popup;
pub(crate) mod pose;
pub(crate) mod radio;
pub(crate) mod reach;
pub(crate) mod row;
pub(crate) mod ruler;
pub(crate) mod scroll;
pub(crate) mod segments;
pub(crate) mod setting;
pub(crate) mod spoken;
pub(crate) mod switch;
pub(crate) mod thumbnail;
pub(crate) mod tile;
pub(crate) mod verbs;
pub(crate) mod wheel;

/// An element with an id that tests can find: `div().id("name").test_support()`.
///
/// In the product this is a plain [`Stateful`] element.
/// Give every own element with an id this ending, before `track_focus`.
/// Use this name where a function returns one.
pub(crate) type Named = ObservedElement<Stateful<Div>>;
