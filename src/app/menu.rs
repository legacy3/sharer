//! The menu bar of macOS.
//!
//! `ShareR` lives in the status bar, so macOS may not show the menu bar.
//! The keys of its items work regardless.
//! Open and save dialogs take their editing keys from the Edit menu.

use gpui_kit::{
    App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions,
    component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo},
};

use super::{
    commands::{CloseWindow, OpenSettings, Quit},
    native, shell,
};

actions!(sharer, [About, Hide, HideOthers, ShowAll, Minimize]);

/// Show the menus.
///
/// Each item looks up its key only once, so the common commands must have theirs already.
pub(super) fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    cx.on_action(|_: &About, cx| {
        cx.activate(true);
        // The panel takes the keyboard from a window of gpui, which must not be borrowed then.
        cx.spawn(async |_| native::show_about()).detach();
    });
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| shell::minimize(cx));

    cx.set_menus([
        Menu::new("ShareR").items([
            MenuItem::action("About ShareR", About),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide ShareR", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit ShareR", Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        // macOS recognizes this menu by its name and adds the open windows.
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Close", CloseWindow),
        ]),
    ]);
}
