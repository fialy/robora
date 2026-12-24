#!/usr/bin/env bash
# Build a minimal macOS .app bundle so SFSpeechRecognizer and the camera
# can prompt for microphone, speech-recognition and camera permissions. Running the raw target
# binary via `cargo run` won't trigger consent — macOS only shows the
# prompt for code hosted inside a signed bundle with the right Info.plist
# keys.
#
# Usage:
#   scripts/bundle.sh [--release]     # build and open the .app
#
# Output: target/bundle/Robora.app

set -euo pipefail

PROFILE="debug"
if [[ "${1:-}" == "--release" ]]; then
  PROFILE="release"
fi

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$REPO_ROOT/target/bundle/Robora.app"
BIN_SRC="$REPO_ROOT/target/$PROFILE/learning-skills-app"

cd "$REPO_ROOT"
if [[ "$PROFILE" == "release" ]]; then
  cargo build --release
else
  cargo build
fi

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS"
mkdir -p "$APP_DIR/Contents/Resources"
cp "$BIN_SRC" "$APP_DIR/Contents/MacOS/learning-skills-app"

cat > "$APP_DIR/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Robora</string>
  <key>CFBundleDisplayName</key><string>Robora</string>
  <key>CFBundleExecutable</key><string>learning-skills-app</string>
  <key>CFBundleIdentifier</key><string>io.github.fialy.robora</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>To dictate text into your notes.</string>
  <key>NSSpeechRecognitionUsageDescription</key>
  <string>To turn your dictation into text.</string>
  <key>NSCameraUsageDescription</key>
  <string>To take photos for your notes.</string>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Robora uses your local network to sync with your iPhone.</string>
  <key>NSBonjourServices</key>
  <array><string>_lskills._tcp</string></array>
  <!-- A pack page's "Open in Robora": robora://pack/<id> (crates/packs/src/link.rs). -->
  <key>CFBundleURLTypes</key>
  <array><dict>
    <key>CFBundleURLName</key><string>io.github.fialy.robora</string>
    <key>CFBundleURLSchemes</key><array><string>robora</string></array>
  </dict></array>
</dict>
</plist>
PLIST

# Ad-hoc sign so macOS lets the bundle hold TCC consent across launches.
# A real distribution signs with a Developer ID instead.
codesign --force --sign - "$APP_DIR" >/dev/null

echo "built: $APP_DIR"
open "$APP_DIR"
