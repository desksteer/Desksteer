#!/bin/sh
# Make Desksteer.app from the debug build of the window (`desksteer-app`).
#
#   scripts/bundle.sh [FOLDER]
#
# The bundle is written to FOLDER (default: target/debug). This script builds the bundle and does nothing else: it
# does not open it, and it installs nothing. The signature is ad hoc: good for running on the machine that built it.
#
# The app shows no Dock icon and no menu bar (LSUIElement). The two usage texts are what the system shows when the
# app first asks for the microphone and for speech recognition, which it does when voice is first switched on.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-"$here/target/debug"}
cargo=${CARGO:-cargo}
command -v "$cargo" >/dev/null 2>&1 || cargo="$HOME/.cargo/bin/cargo"

"$cargo" build --manifest-path "$here/Cargo.toml" --features app --bin desksteer-app -j 2

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/Cargo.toml" | head -1)
app="$out/Desksteer.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$here/target/debug/desksteer-app" "$app/Contents/MacOS/Desksteer"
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
codesign --force --sign - "$app"
echo "$app"
