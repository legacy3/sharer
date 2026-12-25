# accesskit_unix, with one repair

This is version 0.22.1 of [`accesskit_unix`](https://crates.io/crates/accesskit_unix), the part of [AccessKit](https://github.com/AccessKit/accesskit) that tells screen readers on Linux what a window shows. ShareR uses it through GPUI. The code belongs to the AccessKit authors, see `LICENSE-MIT`.

One thing differs from the release, in `emit_cache_signal` in `src/atspi/bus.rs`: the item that a cache signal carries is sent as one argument. The release sends its fields as separate arguments, and readers drop such a signal. They then never learn that a control came back, so Orca stayed silent on every control of a page that was opened for the second time.

AccessKit repaired this in 0.24.1. Delete this folder and its line under `[patch.crates-io]` in `Cargo.toml` as soon as GPUI asks for that version or a later one.
