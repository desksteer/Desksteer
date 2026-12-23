# Licenses of what a release bundle carries

`scripts/bundle-release.sh` can put an unmodified copy of [Cua Driver](https://github.com/trycua/cua) inside
Desksteer.app. Cua Driver is not part of this repository: these two files are its license and its own third-party
notices, kept here so that every bundle that carries it also carries them
(`Desksteer.app/Contents/Resources/licenses/`).

- `cua-driver-LICENSE.txt`: the MIT License of Cua Driver, Copyright (c) 2025 Cua AI, Inc.
- `cua-driver-THIRD_PARTY_NOTICES.md`: `libs/cua-driver/rust/THIRD_PARTY_NOTICES.md` of that project, as of its
  releases 0.78.0 and 0.84.1 (the file is the same in both).

The licenses of the Rust crates the two programs are built from are not kept here: the script collects them from the
crates themselves at build time (`scripts/crate-licenses.py`) into `rust-crates.txt` in the same folder of the bundle.
