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

## The window (`--features app`)

The floating window (`desksteer-app`, macOS) is built only with the cargo feature `app`. The default build and its
tests compile none of what follows. The feature adds eight direct dependencies, all optional, all from the objc2
project: bindings to frameworks of the system, each with the classes it uses and nothing else, and the crate for the
blocks some of their calls take:

| Crate | Requirement | Features | Used for |
|---|---|---|---|
| `objc2` | 0.6 | default | messages to the system's objects, and the app's two classes |
| `objc2-foundation` | 0.3 | `std`, `NSArray`, `NSBundle`, `NSDate`, `NSError`, `NSGeometry`, `NSLocale`, `NSNotification`, `NSObjCRuntime`, `NSRunLoop`, `NSString`, `NSTimer`, `NSURL`, `objc2-core-foundation` | strings, rectangles, the timer; for voice: the language, the recogniser's errors, the app's own description |
| `objc2-app-kit` | 0.3 | `std`, `NSActionCell`, `NSApplication`, `NSButton`, `NSButtonCell`, `NSCell`, `NSColor`, `NSControl`, `NSEvent`, `NSFont`, `NSFontDescriptor`, `NSGraphics`, `NSImage`, `NSMenu`, `NSMenuItem`, `NSPanel`, `NSParagraphStyle`, `NSPopUpButton`, `NSResponder`, `NSRunningApplication`, `NSScreen`, `NSSecureTextField`, `NSText`, `NSTextField`, `NSView`, `NSVisualEffectView`, `NSWindow`, `NSWorkspace`, `objc2-core-foundation` | the windows and what is in them; `NSSecureTextField` is the key field of the set-up page |
| `objc2-core-foundation` | 0.3 | `std`, `CFCGTypes`, `CFMachPort`, `CFRunLoop` | the run loop source of the event tap |
| `objc2-core-graphics` | 0.3 | `std`, `CGEvent`, `CGEventTypes` | the listen-only event tap, and the system's question about it |
| `objc2-speech` | 0.3 | `std`, `SFSpeechRecognitionRequest`, `SFSpeechRecognitionResult`, `SFSpeechRecognitionTask`, `SFSpeechRecognizer`, `SFTranscription`, `block2`, `objc2-avf-audio` | voice: the system's speech recognition, on the device only |
| `objc2-avf-audio` | 0.3 | `std`, `AVAudioApplication`, `AVAudioBuffer`, `AVAudioEngine`, `AVAudioFormat`, `AVAudioIONode`, `AVAudioNode`, `AVAudioTime`, `AVAudioTypes`, `block2` | voice: the microphone, and the permission to use it |
| `block2` | 0.6 | default | the blocks that the calls of the two crates above take (what was heard, the microphone's sound, the answers to the two permissions) |

They bring three more crates into `Cargo.lock`: `objc2-encode` (part of the same project, needed by `objc2`),
`bitflags` (needed by the bindings for every set of flags, such as a window's style: the classes above cannot be
used without it) and `dispatch2` (an optional dependency of the bindings that no feature used here switches on: it
is in the lock file and is never compiled). The three crates for voice bring nothing further: their own optional
dependencies (`objc2-core-audio`, `objc2-core-audio-types`, `objc2-core-media` and others) are switched off and are
not in the lock file.

The features of the two voice crates also switch on, inside `objc2-foundation`, the classes their signatures name
(`NSData`, `NSDictionary`, `NSObject`, `NSOperation`, `NSSet`, `NSValue`): more of the same crate is compiled, no
other crate.

### System functions declared by hand

Where no crate above covers a call, the function is declared in the source as the system's headers declare it:

| Function | Framework | File | Used for |
|---|---|---|---|
| `GetApplicationEventTarget` | Carbon | `src/app/hotkey.rs` | where the app's hot key events arrive |
| `InstallEventHandler` | Carbon | `src/app/hotkey.rs` | the function that is called when the hot key is pressed |
| `RegisterEventHotKey` | Carbon | `src/app/hotkey.rs` | the shortcut that shows and hides the window from anywhere (needs no permission) |
| `SecKeychainFindGenericPassword` | Security | `src/app/keychain.rs` | whether a key is kept for an endpoint, and reading it for a request |
| `SecKeychainAddGenericPassword` | Security | `src/app/keychain.rs` | keeping a key that is entered in the set-up page |
| `SecKeychainItemModifyAttributesAndData` | Security | `src/app/keychain.rs` | putting a new key in the place of the one that is kept |
| `SecKeychainItemDelete` | Security | `src/app/keychain.rs` | "Forget key" |
| `SecKeychainItemFreeContent` | Security | `src/app/keychain.rs` | giving back the copy of a key that the keychain handed over |
| `CFRelease` | CoreFoundation | `src/app/keychain.rs`, `src/app/permit.rs` | giving back a keychain entry, and the dictionary below |
| `AXIsProcessTrusted` | ApplicationServices | `src/app/permit.rs` | whether the app itself has Accessibility (asks nothing) |
| `AXIsProcessTrustedWithOptions`, with the constant `kAXTrustedCheckOptionPrompt` | ApplicationServices | `src/app/permit.rs` | the system's question about Accessibility, only when the person presses "Allow…" |
| `CGPreflightScreenCaptureAccess` | CoreGraphics | `src/app/permit.rs` | whether the app itself has Screen Recording (asks nothing) |
| `CGRequestScreenCaptureAccess` | CoreGraphics | `src/app/permit.rs` | the system's question about Screen Recording, only when the person presses "Allow…" |
| `CFDictionaryCreate`, with the constants `kCFBooleanTrue`, `kCFTypeDictionaryKeyCallBacks` and `kCFTypeDictionaryValueCallBacks` | CoreFoundation | `src/app/permit.rs` | the one-entry dictionary ("prompt: true") that `AXIsProcessTrustedWithOptions` takes |

The five `SecKeychain…` functions are the older of the system's two keychain interfaces, marked as deprecated in its
headers and still present. They are used because they need nothing but C types; the newer interface (`SecItem…`)
takes dictionaries of system objects, which would mean a ninth crate or many more declarations by hand. The four
functions about permissions exist in `objc2-core-graphics` and in a crate for ApplicationServices as well; declaring
them by hand adds no feature and no crate.

Three messages are sent without a typed binding, in `src/app/main.rs`: `layer` to a view, and `setCornerRadius:` and
`setMasksToBounds:` to that layer (the round corners of the window). The typed binding would be a sixth crate
(`objc2-quartz-core`).

## Every crate in `Cargo.lock`

57 crates besides the client itself. 30 are compiled on macOS in the default build (3 of them only at build time);
10 more are compiled only with the `app` feature; the other 17 are in the lock file for other platforms (`windows*`,
`wasi`), for a version pin that is never built (`serde_derive` and what it needs) or as an optional dependency that
nothing switches on (`dispatch2`), and are not compiled here.

Versions and licenses are what `cargo metadata --locked --format-version 1` reports (the `license` field of each crate).
Direct dependencies are in bold.

| Crate | Version | License | Role |
|---|---|---|---|
| base64 | 0.23.1 | MIT OR Apache-2.0 | transitive |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | `app` feature only: transitive (the flag types of the bindings) |
| **block2** | 0.6.2 | MIT | `app` feature only: direct |
| bytes | 1.12.2 | MIT | transitive |
| cc | 1.15.0 | MIT OR Apache-2.0 | build time only (compiles the C and assembly parts of `ring`) |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | transitive |
| dispatch2 | 0.3.1 | Zlib OR Apache-2.0 OR MIT | not compiled (optional dependency of the bindings, switched off) |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 | build time only (compiles the C and assembly parts of `ring`) |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | transitive |
| http | 1.6.0 | MIT OR Apache-2.0 | transitive |
| httparse | 1.10.1 | MIT OR Apache-2.0 | transitive |
| itoa | 1.0.19 | MIT OR Apache-2.0 | transitive |
| libc | 0.2.192 | MIT OR Apache-2.0 | transitive |
| log | 0.4.35 | MIT OR Apache-2.0 | transitive |
| memchr | 2.8.4 | Unlicense OR MIT | transitive |
| **objc2** | 0.6.5 | MIT | `app` feature only: direct |
| **objc2-app-kit** | 0.3.2 | Zlib OR Apache-2.0 OR MIT | `app` feature only: direct |
| **objc2-avf-audio** | 0.3.2 | Zlib OR Apache-2.0 OR MIT | `app` feature only: direct |
| **objc2-core-foundation** | 0.3.2 | Zlib OR Apache-2.0 OR MIT | `app` feature only: direct |
| **objc2-core-graphics** | 0.3.2 | Zlib OR Apache-2.0 OR MIT | `app` feature only: direct |
| objc2-encode | 4.1.0 | MIT | `app` feature only: transitive |
| **objc2-foundation** | 0.3.2 | MIT | `app` feature only: direct |
| **objc2-speech** | 0.3.2 | Zlib OR Apache-2.0 OR MIT | `app` feature only: direct |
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
- `objc2-app-kit`, `objc2-avf-audio`, `objc2-core-foundation`, `objc2-core-graphics`, `objc2-speech` (`app` feature),
  `dispatch2` (not compiled): Zlib OR Apache-2.0 OR MIT.
- `memchr`: Unlicense OR MIT. `wasi` (not compiled): Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT.

To make this list again after a dependency changes: `cargo metadata --locked --format-version 1`, and
`cargo metadata --locked --format-version 1 --filter-platform aarch64-apple-darwin` for the crates that are compiled
(add `--features app` for the window's).
