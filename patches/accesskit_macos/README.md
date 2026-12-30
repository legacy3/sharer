# accesskit_macos, with one repair

This is version 0.26.3 of [`accesskit_macos`](https://crates.io/crates/accesskit_macos), the part of [AccessKit](https://github.com/AccessKit/accesskit) that tells VoiceOver on macOS what a window shows. ShareR uses it through GPUI. The code belongs to the AccessKit authors, see `LICENSE-MIT`. Parts of `src/node.rs` come from Chromium, see `LICENSE.chromium`.

One thing differs from the release: `src/subclass.rs` is the file of version 0.27.3, which has [this repair](https://github.com/AccessKit/accesskit/pull/835). AccessKit gives the view of a window another class. AppKit observes that view for the Touch Bar, and for this it changes the class once more. When a window closed, the release put the first class back while AppKit was still observing. AppKit could not end that any more, and its exception ended ShareR. This happened on Macs with a Touch Bar, and on others while an iPad showed one. Now the class stays if somebody observes the view.

GPUI cannot use 0.27 itself, because it needs AccessKit 0.24. AccessKit tests the repair in its own repository. Delete this folder and its line under `[patch.crates-io]` in `Cargo.toml` as soon as GPUI asks for version 0.27.2 or a later one.
