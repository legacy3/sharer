# cap-primitives, with one repair

This is version 4.0.3 of [`cap-primitives`](https://crates.io/crates/cap-primitives), the part of [cap-std](https://github.com/bytecodealliance/cap-std) that talks to the system. ShareR reaches the files of its captures and of its profile through it. The code belongs to its authors, see `COPYRIGHT`.

One thing differs from the release, in `get_path` in `src/windows/fs/get_path.rs`: a folder on a network drive keeps the two backslashes in front of its server. Windows calls it `\\?\UNC\server\share`, and the release takes away only the first four characters. That leaves a relative path, so no file on such a drive could be renamed or removed. ShareR could not save a capture there, and left an empty file and a `.part` file behind each time. The tests beside it run on Windows with `cargo test -p cap-primitives`.

cap-std knows this as [issue 453](https://github.com/bytecodealliance/cap-std/issues/453). Delete this folder, its line under `[patch.crates-io]` in `Cargo.toml`, and the step of `ci.yml` and `release.yml` that runs its tests as soon as cap-std has a release with the repair.
