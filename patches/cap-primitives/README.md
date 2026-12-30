# cap-primitives, with two repairs

This is version 4.0.3 of [`cap-primitives`](https://crates.io/crates/cap-primitives), the part of [cap-std](https://github.com/bytecodealliance/cap-std) that talks to the system. ShareR reaches the files of its captures and of its profile through it. The code belongs to its authors, see `COPYRIGHT`.

Two things differ from the release. The tests beside them run on Windows with `cargo test -p cap-primitives`.

- `get_path` in `src/windows/fs/get_path.rs` keeps the two backslashes in front of the server of a network drive. Windows calls such a folder `\\?\UNC\server\share`, and the release takes away only the first four characters. That leaves a relative path, so no file on such a drive could be renamed or removed. ShareR could not save a capture there, and left an empty file and a `.part` file behind each time. cap-std knows this as [issue 453](https://github.com/bytecodealliance/cap-std/issues/453).
- `CreateFileAtW` in `src/windows/fs/create_file_at_w.rs` gets the name of a file with a zero behind it from `open_at` in `open_unchecked.rs`. Windows takes the name by its length and does not need the zero. But cap-std has heard of security programs that look at every file that a program opens, and read its name until a zero comes. With the release they can read too far, and then the program crashes. ShareR was not tested with one of them. This is [change 430](https://github.com/bytecodealliance/cap-std/pull/430) of cap-std as it was merged after 4.0.3. Only the test is new.

Delete this folder, its line under `[patch.crates-io]` in `Cargo.toml`, and the step of `ci.yml` and `release.yml` that runs its tests as soon as cap-std has a release with both repairs.
