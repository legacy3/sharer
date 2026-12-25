# gpui_platform_windows, with three repairs

This is version 0.3.0 of [`gpui_platform_windows`](https://crates.io/crates/gpui_platform_windows), the part of [GPUI](https://github.com/zed-industries/gpui) that opens and draws windows on Windows. The code belongs to its authors, see `LICENSE-APACHE`. `Cargo.toml` is written by hand and asks for the same crates as the release.

Three things differ from the release. A comment that begins with "Changed for ShareR" marks each of them.

- `handle_size_msg` in `src/events.rs` passes on the size that a window has when it comes back from the taskbar. The release only does that for a window that was not minimized. After a change of the resolution, for example by Remote Desktop, the picture kept its old size: it was stretched, or cut off, until somebody resized the window.
- `begin_vsync_thread` in `src/platform.rs` tries again every second while there is no graphics device, for example because a driver is being replaced. The release ends the thread, and no window is drawn any more until ShareR is started again.
- `retrieve_duration` in `src/vsync.rs` calculates with ticks per second. The release divides by whole ticks per microsecond. That is a division by zero for the refresh rate of a display, which it uses when Windows gives no useful interval, and it ends the same thread. The test beside it runs in a checkout of GPUI.

Delete this folder and its line under `[patch.crates-io]` in `Cargo.toml` as soon as GPUI has a release with these repairs.
