# arboard, with six repairs

This is version 3.7.0 of [`arboard`](https://crates.io/crates/arboard), which reads and writes the clipboard for ShareR. The code belongs to the Arboard contributors, see `LICENSE-APACHE.txt` and `LICENSE-MIT.txt`. `Cargo.toml` is the one of the release without its examples. It also asks for `rustix`, which `read_to_end` below needs, turns off two warnings that Cargo hides for a release, and keeps the copy from being published.

Six things differ from the release. A comment that begins with "Changed for ShareR" marks each of them.

- `paths_from_uri_list` in `src/platform/linux/mod.rs` leaves out the NUL that PCManFM puts behind a list of files. In the release it becomes a part of the last name, and no file is called that.
- `handle_selection_request` in `src/platform/linux/x11.rs` gives out copied text under each name that it offers. The release offers `text/plain;charset=UTF-8` and then refuses it. GNOME passes that name on from XWayland, so a link of ShareR could not be pasted into Chrome 159.
- `write` in `src/platform/linux/x11.rs` refuses what is too large for one request to the X server, which is 16 MiB as a rule. The release takes such a picture and then gives it to nobody. What was on the clipboard before is still there after a refusal.
- `read_to_end` in `src/platform/linux/wayland.rs` gives up after ten seconds in which a program sends nothing. The release waits forever for one that hangs, and ShareR can then neither capture nor upload anything. The test beside it runs in this folder with `cargo test --features wayland-data-control silence`, which leaves a `Cargo.lock` and a `target` to delete.
- `read_single` in `src/platform/linux/x11.rs` says that a program does not answer. The release says that the format is not there. ShareR then waited four seconds for each of eight formats, and called the clipboard empty.
- `Set::file_list` in `src/platform/windows.rs` empties the clipboard before the file goes there. In the release the text or the picture from before stays beside the file, and a program that takes no files pastes that one.

Delete this folder and its line under `[patch.crates-io]` in `Cargo.toml` as soon as arboard has a release with these repairs. `src/clipboard.rs` then has to name the errors of that release in place of `TimedOut` and `TooLarge`. Large contents can also go out in parts, and nothing has to be refused then. The repair for Windows is in the code of arboard already ([#259](https://github.com/1Password/arboard/pull/259)), and the one for the names of text is proposed in [#261](https://github.com/1Password/arboard/pull/261).
