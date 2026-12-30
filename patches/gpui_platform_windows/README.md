# gpui_platform_windows, with six repairs

This is version 0.3.0 of [`gpui_platform_windows`](https://crates.io/crates/gpui_platform_windows), the part of [GPUI](https://github.com/zed-industries/gpui) that opens and draws windows on Windows. The code belongs to its authors, see `LICENSE-APACHE`. `Cargo.toml` is written by hand and asks for the same crates as the release.

Six things differ from the release. A comment that begins with "Changed for ShareR" marks each of them.

- `handle_size_msg` in `src/events.rs` passes on the size that a window has when it comes back from the taskbar. The release only does that for a window that was not minimized. After a change of the resolution, for example by Remote Desktop, the picture kept its old size: it was stretched, or cut off, until somebody resized the window.
- `handle_size_msg` also keeps the callback that draws the window when Windows reports twice in a row that the window is minimized. The release puts it aside for the return, and the second time replaces it with nothing. The window was never drawn again then.
- `begin_vsync_thread` in `src/platform.rs` tries again every second while there is no graphics device, for example because a driver is being replaced. The release ends the thread, and no window is drawn any more until ShareR is started again.
- `retrieve_duration` in `src/vsync.rs` calculates with ticks per second. The release divides by whole ticks per microsecond. That is a division by zero for the refresh rate of a display, which it uses when Windows gives no useful interval, and it ends the same thread.
- `handle_power_broadcast` in `src/platform.rs` runs its callbacks from a task, as [the next version of GPUI](https://github.com/zed-industries/gpui/pull/290) does. Windows can deliver such a message while ShareR changes something, for example during a call to another program. The release then calls GPUI from within itself, and ShareR ends with a panic. `handle_display_change` uses a task as well, like the next version. That repairs nothing: the release already waits there, with a message of its own.
- `handle_msg` in `src/platform.rs` ignores a request to close the hidden window that wakes the main thread. A program such as `taskkill` can send one to every window of another program. The release destroys the window then, and ShareR goes on without ever answering again. Quitting and signing out do not need this message. The hidden windows behind the tray icon and the shortcuts belong to other crates, and such a request still closes them.

The tests beside these repairs run in a checkout of GPUI.

Delete this folder and its line under `[patch.crates-io]` in `Cargo.toml` as soon as GPUI has a release with these repairs.
