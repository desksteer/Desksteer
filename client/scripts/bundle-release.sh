#!/bin/sh
# Make Desksteer.app from the release build: the window, the command-line program and, when one is given, an
# unmodified copy of Cua Driver inside.
#
#   scripts/bundle-release.sh FOLDER [PATH/TO/CuaDriver.app]
#
# The bundle is written to FOLDER/Desksteer.app. This script builds the bundle and does nothing else: it does not
# sign it, does not open it, and installs nothing. Signing and notarization are separate steps for whoever holds
# the signing identity; the copy of Cua Driver keeps the signature it came with and is never signed again.
#
#   TARGETS   the Rust targets to build, separated by spaces (default: the host's). Two targets, for example
#             "aarch64-apple-darwin x86_64-apple-darwin", give one program for both kinds of Mac.
#   CARGO     the cargo to use (default: the one on PATH, else ~/.cargo/bin/cargo)
#
# The build is offline and locked, and the paths of the building machine are replaced in the programs, so that no
# home folder name ends up in them.
#
# In the bundle:
#   Contents/MacOS/Desksteer             the window
#   Contents/Helpers/desksteer           the command-line program
#   Contents/Helpers/CuaDriver.app       Cua Driver, when one is given
#   Contents/Resources/licenses/         this project's LICENSE and NOTICE, the licenses of the Rust crates the
#                                        programs are built from, and Cua Driver's license and notices
set -eu

[ $# -ge 1 ] || { echo "usage: scripts/bundle-release.sh FOLDER [PATH/TO/CuaDriver.app]" >&2; exit 2; }
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
driver=${2:-}
cargo=${CARGO:-cargo}
command -v "$cargo" >/dev/null 2>&1 || cargo="$HOME/.cargo/bin/cargo"
host=$(rustc -vV 2>/dev/null | sed -n 's/^host: //p')
[ -n "$host" ] || host=$("$(dirname "$cargo")/rustc" -vV | sed -n 's/^host: //p')
targets=${TARGETS:-$host}
cargo_home=${CARGO_HOME:-"$HOME/.cargo"}
built="$out/target"

# the last prefix that matches is the one that is applied: the home folder first, what is inside it after
RUSTFLAGS="--remap-path-prefix=$HOME=home --remap-path-prefix=$cargo_home=cargo --remap-path-prefix=$here=desksteer"
export RUSTFLAGS
for target in $targets; do
    CARGO_TARGET_DIR="$built" "$cargo" build --manifest-path "$here/Cargo.toml" --release --offline --locked \
        --features app --bin desksteer --bin desksteer-app --target "$target" -j 4
done

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/Cargo.toml" | head -1)
app="$out/Desksteer.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources/licenses"

# one program per name: of the one target, or of all of them joined
join() {
    name=$1
    to=$2
    set --
    for target in $targets; do
        set -- "$@" "$built/$target/release/$name"
    done
    if [ $# -eq 1 ]; then cp "$1" "$to"; else lipo -create -output "$to" "$@"; fi
}
join desksteer-app "$app/Contents/MacOS/Desksteer"
join desksteer "$app/Contents/Helpers/desksteer"

licenses="$app/Contents/Resources/licenses"
cp "$repo/LICENSE" "$licenses/LICENSE.txt"
cp "$repo/NOTICE" "$licenses/NOTICE.txt"
python3 "$here/scripts/crate-licenses.py" "$cargo" "$here/Cargo.toml" $targets > "$licenses/rust-crates.txt"

# Cua Driver needs macOS 13; the programs alone run on 11
minimum=11.0
if [ -n "$driver" ]; then
    [ -x "$driver/Contents/MacOS/cua-driver" ] || { echo "$driver is not a Cua Driver app" >&2; exit 1; }
    codesign --verify --deep --strict "$driver" || { echo "the signature of $driver is not valid: it is not copied" >&2; exit 1; }
    ditto "$driver" "$app/Contents/Helpers/CuaDriver.app"
    codesign --verify --deep --strict "$app/Contents/Helpers/CuaDriver.app"
    cp "$here/licenses/cua-driver-LICENSE.txt" "$here/licenses/cua-driver-THIRD_PARTY_NOTICES.md" "$licenses/"
    needs=$(/usr/libexec/PlistBuddy -c "Print :LSMinimumSystemVersion" "$driver/Contents/Info.plist" 2>/dev/null || true)
    minimum=${needs:-13.0}
fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>com.desksteer.app</string>
    <key>CFBundleName</key>
    <string>Desksteer</string>
    <key>CFBundleDisplayName</key>
    <string>Desksteer</string>
    <key>CFBundleExecutable</key>
    <string>Desksteer</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSMinimumSystemVersion</key>
    <string>$minimum</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
    <key>NSMicrophoneUsageDescription</key>
    <string>Desksteer listens to your instruction when you choose voice.</string>
    <key>NSSpeechRecognitionUsageDescription</key>
    <string>Desksteer turns your spoken instruction into text when you choose voice.</string>
</dict>
</plist>
PLIST
echo "$app"
