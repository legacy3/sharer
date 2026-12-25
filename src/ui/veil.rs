//! Leaves a window open while nothing of it can be seen.
//!
//! On Wayland no program can hide its window, and none can say where a new one belongs.
//! While a picture is taken, the window therefore stays where it is and draws nothing.
//! Whatever is behind it can be seen, and pressed as well.
//! A frame that the compositor draws around the window stays, and so does the order of tiles.

use gpui_kit::{
    AnyElement, App, Context, Empty, Entity, InteractiveElement as _, IntoElement, Render, Window,
    base::RootPlugin, component::Root, div, prelude::FluentBuilder as _,
};

use crate::app::shell;

/// Lies over everything in a window, also over its frame, its menus, and its dialogs.
#[derive(Debug, Default)]
struct Veil {
    is_drawn: bool,
}

/// Give a veil to every window that opens from now on.
///
/// Call it after everything else that draws around a page. The last one encloses the others.
pub(super) fn init(cx: &mut App) {
    Root::register_plugin::<Veil>(cx, |_, _| Veil::default());
}

/// Let the next frame of a window be empty, and press through it.
///
/// Returns whether that is possible.
pub(crate) fn draw(window: &mut Window, cx: &mut App) -> bool {
    let Some(veil) = veil(window, cx) else {
        return false;
    };

    set(&veil, true, cx);
    window.set_input_region(Some(&[]));

    true
}

/// Show the window again as it is now.
pub(crate) fn lift(window: &Window, cx: &mut App) {
    if let Some(veil) = veil(window, cx) {
        set(&veil, false, cx);
        window.set_input_region(None);
    }
}

fn veil(window: &Window, cx: &App) -> Option<Entity<Veil>> {
    window.root::<Root>().flatten()?.read(cx).plugin()
}

fn set(veil: &Entity<Veil>, is_drawn: bool, cx: &mut App) {
    veil.update(cx, |veil, cx| {
        veil.is_drawn = is_drawn;
        cx.notify();
    });
}

impl Render for Veil {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl RootPlugin for Veil {
    fn decorate(
        &self,
        surface: AnyElement,
        _: &Root,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        if !self.is_drawn {
            return surface;
        }

        // Whatever has the focus keeps it. It would look for another place in an empty window.
        div()
            .when_some(window.focused(cx), |veil, focus| veil.track_focus(&focus))
            .on_key_down(|_, _, cx| shell::empty_window_used(cx))
            .into_any_element()
    }

    fn has_open_layers(&self, _: &App) -> bool {
        false
    }
}
