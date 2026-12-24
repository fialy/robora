#!/usr/bin/env bash
# The release build of the Mac app: a .app and a .dmg for testers.
#
#   scripts/release.sh               # build, bundle, sign ad-hoc, make the .dmg
#   scripts/release.sh --notarize    # also notarize and staple (owner only)
#   scripts/release.sh --owner-openrouter
#                                    # the owner's own build, with OpenRouter:
#                                    # ...-OWNER-openrouter.dmg, signed ad-hoc,
#                                    # never notarized, never for testers
#
# Output: target/release-bundle/Robora.app and
#         target/release-bundle/Robora-<version>-<build>.dmg
# (target/ is CARGO_TARGET_DIR when that's set).
# It opens nothing.
#
# The version is Cargo.toml's (CFBundleShortVersionString). The build
# number (CFBundleVersion) is LSKILLS_BUILD if set, else the commit count.
#
# OWNER STEPS (they need the Apple Developer account; nothing secret is in
# the repo or on a command line):
#   1. Install the "Developer ID Application" certificate in the login
#      Keychain (Xcode > Settings > Accounts > Manage Certificates).
#   2. Once, store the notarizing login in the Keychain:
#        xcrun notarytool store-credentials lskills-notary \
#          --apple-id <you> --team-id <TEAMID>
#      (it asks for an app-specific password itself).
#   3. Then:
#        LSKILLS_SIGN_IDENTITY="Developer ID Application: <Name> (<TEAMID>)" \
#        LSKILLS_NOTARY_PROFILE=lskills-notary scripts/release.sh --notarize
#
# Without LSKILLS_SIGN_IDENTITY it signs ad-hoc: fine on this Mac, but
# other Macs' Gatekeeper refuses it.

set -euo pipefail

# The binary's file name (cargo's), which the bundle runs.
APP_NAME="learning-skills-app"
# The name people see: the .app, the Dock, the .dmg (robora-rename.md).
DISPLAY_NAME="Robora"
# The app's ID (owner, 2026-12-24); it may change once more before the
# first public build (docs/parked/tasks/bundle-id.md).
BUNDLE_ID="io.github.fialy.robora"
MIN_MACOS="12.0"

# The [package] version in Cargo.toml at $1.
version_from_cargo() {
  awk '
    /^\[/ { in_pkg = ($0 == "[package]") }
    in_pkg && /^version[[:space:]]*=/ {
      gsub(/^version[[:space:]]*=[[:space:]]*"|".*$/, ""); print; exit
    }' "$1"
}

# LSKILLS_BUILD if set (digits only), else the number of commits.
build_number() {
  local n="${LSKILLS_BUILD:-}"
  if [[ -z "$n" ]]; then
    n="$(git -C "$(dirname "${BASH_SOURCE[0]}")/.." rev-list --count HEAD)"
  fi
  if [[ ! "$n" =~ ^[0-9]+$ ]]; then
    echo "release: the build number must be digits, got '$n'" >&2
    return 1
  fi
  echo "$n"
}

# Info.plist at $1 for version $2, build $3.
write_info_plist() {
  cat > "$1" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$DISPLAY_NAME</string>
  <key>CFBundleDisplayName</key><string>$DISPLAY_NAME</string>
  <key>CFBundleExecutable</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>$2</string>
  <key>CFBundleVersion</key><string>$3</string>
  <key>LSMinimumSystemVersion</key><string>$MIN_MACOS</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>To dictate text into your notes.</string>
  <key>NSSpeechRecognitionUsageDescription</key>
  <string>To turn your dictation into text.</string>
  <key>NSCameraUsageDescription</key>
  <string>To take photos for your notes.</string>
  <key>NSLocalNetworkUsageDescription</key>
  <string>$DISPLAY_NAME uses your local network to sync with your iPhone.</string>
  <key>NSBonjourServices</key>
  <array><string>_lskills._tcp</string></array>
  <!-- A pack page's "Open in Robora": robora://pack/<id> (crates/packs/src/link.rs). -->
  <key>CFBundleURLTypes</key>
  <array><dict>
    <key>CFBundleURLName</key><string>$BUNDLE_ID</string>
    <key>CFBundleURLSchemes</key><array><string>robora</string></array>
  </dict></array>
</dict>
</plist>
PLIST
}

# The app's icon (assets/AppIcon.icns, from repo $1) into the .app at $2.
put_icon() {
  cp "$1/assets/AppIcon.icns" "$2/Contents/Resources/AppIcon.icns"
}

# The hardened runtime's entitlements at $1: the microphone (dictation,
# live voice) and the camera. Nothing else is asked for.
write_entitlements() {
  cat > "$1" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>com.apple.security.device.audio-input</key><true/>
  <key>com.apple.security.device.camera</key><true/>
</dict>
</plist>
PLIST
}

# $1 = 1 when notarizing: that needs both the identity and the profile.
check_apple_settings() {
  if [[ "$1" == 1 ]]; then
    if [[ -z "${LSKILLS_SIGN_IDENTITY:-}" ]]; then
      echo "release: --notarize needs LSKILLS_SIGN_IDENTITY (a Developer ID Application certificate)" >&2
      return 1
    fi
    if [[ -z "${LSKILLS_NOTARY_PROFILE:-}" ]]; then
      echo "release: --notarize needs LSKILLS_NOTARY_PROFILE (xcrun notarytool store-credentials)" >&2
      return 1
    fi
  fi
}

# The licence notices (scripts/notices.py, run as $1) into the .app at
# $2: Contents/Resources/Licences.txt, which Settings › About opens. It
# stops the release at a licence off the checked list, or one without
# its text.
write_notices() {
  local out="$2/Contents/Resources/Licences.txt"
  if ! python3 "$1" "$out"; then
    echo "release: the licence notices couldn't be written (above)" >&2
    return 1
  fi
  if [[ ! -s "$out" ]]; then
    echo "release: the licence notices are missing from the bundle" >&2
    return 1
  fi
}

# $1 = 1 when notarizing (a build for testers): the feedback address in
# $2 (src/feedback.rs) has to be a real one, not the `.invalid`
# placeholder. The owner's own builds and the first tester's go without.
check_feedback_address() {
  [[ "$1" == 1 ]] || return 0
  local address
  address="$(sed -n 's/^pub const FEEDBACK_ADDRESS: &str = "\(.*\)";$/\1/p' "$2")"
  if [[ -z "$address" || "$address" == *.invalid ]]; then
    echo "release: --notarize needs the feedback address in src/feedback.rs (FEEDBACK_ADDRESS is still the placeholder)" >&2
    return 1
  fi
}

# Sign $1 with the identity (hardened runtime, entitlements $2; a
# timestamp for a Developer ID, which notarizing needs, none for an Apple
# Development one, so his own builds sign offline), or ad-hoc without one.
sign() {
  if [[ "${LSKILLS_SIGN_IDENTITY:-}" == "Apple Development: "* ]]; then
    codesign --force --options runtime --timestamp=none \
      ${2:+--entitlements "$2"} --sign "$LSKILLS_SIGN_IDENTITY" "$1"
  elif [[ -n "${LSKILLS_SIGN_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp \
      ${2:+--entitlements "$2"} --sign "$LSKILLS_SIGN_IDENTITY" "$1"
  else
    codesign --force ${2:+--entitlements "$2"} --sign - "$1"
  fi
}

# The .dmg at $2 for the .app at $1, its volume named $3: the app and a
# link to /Applications to drag it onto. Its staging folder goes, also
# when hdiutil fails.
make_dmg() {
  local stage rc=0
  stage="$(mktemp -d)"
  cp -R "$1" "$stage/" && ln -s /Applications "$stage/Applications" &&
    hdiutil create -quiet -volname "$3" -srcfolder "$stage" -ov -format UDZO "$2" || rc=$?
  rm -rf "$stage"
  return "$rc"
}

# The owner's own features (`openrouter`: his key, his account) are never
# in a release: not on by default in Cargo.toml at $1.
check_no_owner_features() {
  if awk '/^\[features\]/ { f = 1; next } /^\[/ { f = 0 } f && /^default[[:space:]]*=/' "$1" | grep -q openrouter; then
    echo "release: the openrouter feature is for the owner's own build only; it can't be in a release" >&2
    return 1
  fi
}

# The options: sets `notarize` and `owner` (1 or 0), or refuses them.
# The owner's build is never notarized nor signed for others: nothing of
# it can go to testers.
parse_args() {
  notarize=0
  owner=0
  for arg in "$@"; do
    case "$arg" in
      --notarize) notarize=1 ;;
      --owner-openrouter) owner=1 ;;
      *) echo "usage: scripts/release.sh [--notarize | --owner-openrouter]" >&2; return 2 ;;
    esac
  done
  if [[ "$owner" == 1 && "$notarize" == 1 ]]; then
    echo "release: --owner-openrouter is the owner's own build; it's never notarized" >&2
    return 1
  fi
  # His own build may carry his Apple Development certificate (one identity
  # from build to build, so his Keychain items stop asking; keychain-prompt.md),
  # never one that signs for others.
  if [[ "$owner" == 1 && -n "${LSKILLS_SIGN_IDENTITY:-}" \
        && "$LSKILLS_SIGN_IDENTITY" != "Apple Development: "* ]]; then
    echo "release: --owner-openrouter is signed ad-hoc or with an Apple Development identity only" >&2
    return 1
  fi
}

# Where cargo builds, for the repository at $1.
target_dir() {
  echo "${CARGO_TARGET_DIR:-$1/target}"
}

# And not in the binary at $1, however it got there.
check_binary_has_no_owner_features() {
  if LC_ALL=C grep -q "openrouter.ai" "$1"; then
    echo "release: this build has OpenRouter in it (the owner's own build); it can't be released" >&2
    return 1
  fi
}

main() {
  local notarize owner
  parse_args "$@" || exit $?
  check_apple_settings "$notarize"

  local root target out version build app dmg ent
  root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  check_feedback_address "$notarize" "$root/src/feedback.rs"

  target="$(target_dir "$root")"
  out="$target/release-bundle"
  version="$(version_from_cargo "$root/Cargo.toml")"
  build="$(build_number)"
  app="$out/$DISPLAY_NAME.app"
  dmg="$out/$DISPLAY_NAME-$version-$build.dmg"
  echo "release: $DISPLAY_NAME $version ($build)"

  check_no_owner_features "$root/Cargo.toml"
  if [[ "$owner" == 1 ]]; then
    dmg="$out/$DISPLAY_NAME-$version-$build-OWNER-openrouter.dmg"
    echo "release: the owner's own build, with OpenRouter: not for testers"
    (cd "$root" && cargo build --release --bin "$APP_NAME" --features openrouter)
  else
    (cd "$root" && cargo build --release --bin "$APP_NAME")
    check_binary_has_no_owner_features "$target/release/$APP_NAME"
  fi

  rm -rf "$app" "$dmg"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$target/release/$APP_NAME" "$app/Contents/MacOS/$APP_NAME"
  write_info_plist "$app/Contents/Info.plist" "$version" "$build"
  put_icon "$root" "$app"
  write_notices "$root/scripts/notices.py" "$app"
  ent="$out/app.entitlements"
  write_entitlements "$ent"
  sign "$app" "$ent"
  codesign --verify --strict "$app"

  make_dmg "$app" "$dmg" "$DISPLAY_NAME"
  if [[ -n "${LSKILLS_SIGN_IDENTITY:-}" ]]; then
    sign "$dmg" ""
  fi

  if [[ "$notarize" == 1 ]]; then
    # OWNER STEP: sends the .dmg to Apple and waits (a few minutes).
    xcrun notarytool submit "$dmg" --keychain-profile "$LSKILLS_NOTARY_PROFILE" --wait
    xcrun stapler staple "$dmg"
    spctl --assess --type open --context context:primary-signature --verbose "$dmg"
  elif [[ -z "${LSKILLS_SIGN_IDENTITY:-}" ]]; then
    echo "release: signed ad-hoc; for testers, the owner signs and notarizes (see the top of this script)"
  fi
  echo "release: $app"
  echo "release: $dmg"
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  main "$@"
fi
