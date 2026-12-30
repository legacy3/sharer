//! A file on its way into another program.

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext as _, ExternalDragPayload, FileDragPaths, Render, StatefulInteractiveElement,
};

/// Whether a file can leave the window here.
///
/// On Windows and X11, gpui 0.3 takes files from other programs but gives them none.
/// Something that cannot be dropped anywhere is not offered.
pub(crate) fn works(cx: &App) -> bool {
    !cfg!(windows) && cx.compositor_name() != "X11"
}

/// Let an element be dragged out of the window as a file. `below` follows the pointer.
///
/// On Wayland, gpui 0.3 lets the other program choose between a copy and the file itself.
/// A file manager may therefore move it away.
pub(crate) fn as_file<E, V>(element: E, path: PathBuf, below: V, cx: &App) -> E
where
    E: StatefulInteractiveElement,
    V: Render + Clone,
{
    if !works(cx) {
        return element;
    }

    element
        .on_drag(Carried { path, below }, |carried, _, _, cx| {
            cx.new(|_| carried.below.clone())
        })
        .external_drag_payload(|carried: &Carried<V>, _, _| {
            let file = (carried.path.clone(), false);

            Some(ExternalDragPayload::Files(FileDragPaths::new([file])))
        })
}

/// What is in the hand, and what is seen of it.
struct Carried<V> {
    path: PathBuf,
    below: V,
}
