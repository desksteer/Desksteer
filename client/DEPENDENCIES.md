# Dependencies

The client has three direct dependencies:

| Crate | Requirement | Features | Used for |
|---|---|---|---|
| `serde` | 1 | `std` | reading JSON into the client's own ordered value type |
| `serde_json` | 1 | `std` | the JSON parser |
| `ureq` | ~3.5.2 | `rustls` | HTTP and HTTPS to the model endpoint |

`ureq` is held at 3.5: from 3.6.0 on, its `rustls` feature selects the `aws-lc-rs` crypto library, a much larger C build
(`aws-lc-sys`, with the `cmake` crate). In 3.5 the same feature selects `ring`, which needs a C compiler and nothing else. Moving past 3.5 means either
accepting `aws-lc-rs` or naming `rustls` as a fourth direct dependency to choose `ring` by hand.

TLS certificates are checked against the Mozilla root list that `webpki-roots` carries, not against the system keychain.

## Every crate in `Cargo.lock`

46 crates besides the client itself. 30 are compiled on macOS (3 of them only at build time); the other 16 are in
the lock file for other platforms (`windows*`, `wasi`) or for a version pin that is never built (`serde_derive` and what it
needs), and are not compiled here.

Versions and licenses are what `cargo metadata --locked --format-version 1` reports (the `license` field of each crate).
Direct dependencies are in bold.

| Crate | Version | License | Role |
|---|---|---|---|
| base64 | 0.23.1 | MIT OR Apache-2.0 | transitive |
| bytes | 1.12.2 | MIT | transitive |
| cc | 1.15.0 | MIT OR Apache-2.0 | build time only (compiles the C and assembly parts of `ring`) |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | transitive |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 | build time only (compiles the C and assembly parts of `ring`) |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | transitive |
| http | 1.6.0 | MIT OR Apache-2.0 | transitive |
| httparse | 1.10.1 | MIT OR Apache-2.0 | transitive |
| itoa | 1.0.19 | MIT OR Apache-2.0 | transitive |
| libc | 0.2.192 | MIT OR Apache-2.0 | transitive |
| log | 0.4.35 | MIT OR Apache-2.0 | transitive |
| memchr | 2.8.4 | Unlicense OR MIT | transitive |
| once_cell | 1.21.4 | MIT OR Apache-2.0 | transitive |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | transitive |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | not compiled on macOS |
| quote | 1.0.47 | MIT OR Apache-2.0 | not compiled on macOS |
| ring | 0.17.14 | Apache-2.0 AND ISC | transitive |
| rustls | 0.23.49 | Apache-2.0 OR ISC OR MIT | transitive |
| rustls-pki-types | 1.16.0 | MIT OR Apache-2.0 | transitive |
| rustls-webpki | 0.103.17 | ISC | transitive |
| **serde** | 1.0.230 | MIT OR Apache-2.0 | direct |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | transitive |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | not compiled on macOS |
| **serde_json** | 1.0.157 | MIT OR Apache-2.0 | direct |
| shlex | 2.0.1 | MIT OR Apache-2.0 | build time only (compiles the C and assembly parts of `ring`) |
| subtle | 2.6.1 | BSD-3-Clause | transitive |
| syn | 3.0.10 | MIT OR Apache-2.0 | not compiled on macOS |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | not compiled on macOS |
| untrusted | 0.9.0 | ISC | transitive |
| **ureq** | 3.5.2 | MIT OR Apache-2.0 | direct |
| ureq-proto | 0.7.2 | MIT OR Apache-2.0 | transitive |
| utf8-zero | 0.8.1 | MIT OR Apache-2.0 | transitive |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | not compiled on macOS |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 | transitive |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 | not compiled on macOS |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 | not compiled on macOS |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | transitive |
| zmij | 1.0.23 | MIT | transitive |

## Licenses

Every license in the table is permissive; there is no copyleft license among them. The ones that are not MIT or
Apache-2.0:

- `ring`: Apache-2.0 AND ISC.
- `rustls-webpki`, `untrusted`: ISC.
- `subtle`: BSD-3-Clause.
- `webpki-roots`: CDLA-Permissive-2.0, a permissive data license (the crate is the Mozilla root certificate list).
- `unicode-ident` (not compiled): MIT OR Apache-2.0, and Unicode-3.0 for its data tables.
- `memchr`: Unlicense OR MIT. `wasi` (not compiled): Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT.

To make this list again after a dependency changes: `cargo metadata --locked --format-version 1`, and
`cargo metadata --locked --format-version 1 --filter-platform aarch64-apple-darwin` for the crates that are compiled.
