#!/usr/bin/env bash
# Checks for scripts/release.sh, without building anything: the version
# and build number, the Info.plist and entitlements it writes, and the
# rules (nothing opened, no secrets taken as arguments, the Apple steps
# only with the owner's settings).
#
# Usage: scripts/test-release.sh

set -uo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$REPO_ROOT/scripts/release.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
fails=0
pass() { echo "ok    $1"; }
fail() { echo "FAIL  $1"; fails=$((fails + 1)); }
check() { if eval "$2"; then pass "$1"; else fail "$1"; fi; }

if [[ ! -f "$SCRIPT" ]]; then
  echo "FAIL  scripts/release.sh is missing"
  exit 1
fi
# shellcheck source=release.sh
source "$SCRIPT"

# The version is the package's, not a dependency's further down.
cat > "$TMP/Cargo.toml" <<'EOF'
[package]
name = "learning-skills-app"
version = "1.2.3"

[dependencies]
serde = { version = "9.9.9" }
version = "0.0.1"
EOF
check "the version comes from [package] in Cargo.toml" '[[ "$(version_from_cargo "$TMP/Cargo.toml")" == "1.2.3" ]]'
check "the real Cargo.toml gives a version" '[[ "$(version_from_cargo "$REPO_ROOT/Cargo.toml")" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]'

# The build number: LSKILLS_BUILD if set, else the commit count.
check "LSKILLS_BUILD sets the build number" '[[ "$(LSKILLS_BUILD=42 build_number)" == "42" ]]'
check "without it, the commit count" '[[ "$(LSKILLS_BUILD= build_number)" == "$(git -C "$REPO_ROOT" rev-list --count HEAD)" ]]'
check "a build number that isn't a number is refused" '! (LSKILLS_BUILD="1; rm -rf x" build_number >/dev/null 2>&1)'

# The Info.plist: valid, with the version, build and the usage strings.
write_info_plist "$TMP/Info.plist" "1.2.3" "42"
check "Info.plist is valid" 'plutil -lint "$TMP/Info.plist" >/dev/null'
pb() { /usr/libexec/PlistBuddy -c "Print :$1" "$TMP/Info.plist" 2>/dev/null; }
check "CFBundleShortVersionString is the version" '[[ "$(pb CFBundleShortVersionString)" == "1.2.3" ]]'
check "CFBundleVersion is the build number" '[[ "$(pb CFBundleVersion)" == "42" ]]'
check "the executable is named" '[[ "$(pb CFBundleExecutable)" == "learning-skills-app" ]]'
check "the name people see is Robora" '[[ "$(pb CFBundleName)" == "Robora" && "$(pb CFBundleDisplayName)" == "Robora" ]]'
check "the network sentence says Robora" '[[ "$(pb NSLocalNetworkUsageDescription)" == "Robora uses your local network to sync with your iPhone." ]]'
for k in NSMicrophoneUsageDescription NSSpeechRecognitionUsageDescription NSCameraUsageDescription; do
  check "$k is there" '[[ -n "$(pb '"$k"')" ]]'
done

# macOS 15+ asks before an app uses the local network: the hub's
# Bonjour service and why.
check "NSLocalNetworkUsageDescription is there" '[[ "$(pb NSLocalNetworkUsageDescription)" == *iPhone* ]]'
check "NSBonjourServices lists _lskills._tcp" '[[ "$(pb NSBonjourServices:0)" == "_lskills._tcp" ]]'

# A pack page's "Open in Robora" (robora://pack/<id>) opens the app.
check "the app takes robora:// links" '[[ "$(pb CFBundleURLTypes:0:CFBundleURLSchemes:0)" == "robora" && "$(pb CFBundleURLTypes:0:CFBundleURLName)" == "$BUNDLE_ID" ]]'

# The app's icon: named in the Info.plist, copied into the bundle, and
# the committed .icns holds every size macOS asks for.
check "CFBundleIconFile names AppIcon" '[[ "$(pb CFBundleIconFile)" == "AppIcon" ]]'
mkdir -p "$TMP/Icon.app/Contents/Resources"
check "put_icon succeeds" '(put_icon "$REPO_ROOT" "$TMP/Icon.app" >/dev/null 2>&1)'
check "the bundle has Contents/Resources/AppIcon.icns" 'cmp -s "$TMP/Icon.app/Contents/Resources/AppIcon.icns" "$REPO_ROOT/assets/AppIcon.icns"'
if iconutil -c iconset "$REPO_ROOT/assets/AppIcon.icns" -o "$TMP/AppIcon.iconset" 2>/dev/null; then
  for n in 16 32 128 256 512; do
    check "the .icns has ${n}px and its @2x" '[[ -f "$TMP/AppIcon.iconset/icon_'"$n"'x'"$n"'.png" && -f "$TMP/AppIcon.iconset/icon_'"$n"'x'"$n"'@2x.png" ]]'
  done
else
  fail "assets/AppIcon.icns is a readable .icns"
fi

# The entitlements the hardened runtime needs for the mic and camera.
write_entitlements "$TMP/app.entitlements"
check "the entitlements are valid" 'plutil -lint "$TMP/app.entitlements" >/dev/null'
eb() { /usr/libexec/PlistBuddy -c "Print :$1" "$TMP/app.entitlements" 2>/dev/null; }
check "the microphone entitlement" '[[ "$(eb com.apple.security.device.audio-input)" == "true" ]]'
check "the camera entitlement" '[[ "$(eb com.apple.security.device.camera)" == "true" ]]'

# The .dmg from a stand-in .app: made, mountable, holding the app and a
# link to /Applications, and no staging folder left behind.
mkdir -p "$TMP/Fake.app/Contents/MacOS" "$TMP/tmpdirs"
echo x > "$TMP/Fake.app/Contents/MacOS/Fake"
check "make_dmg succeeds" '(TMPDIR="$TMP/tmpdirs" make_dmg "$TMP/Fake.app" "$TMP/out.dmg" Fake >/dev/null 2>&1)'
check "the .dmg is a compressed image" 'hdiutil imageinfo "$TMP/out.dmg" 2>/dev/null | grep -q "Format: UDZO"'
check "no staging folder is left" '[[ -z "$(ls -A "$TMP/tmpdirs")" ]]'
if mnt="$(hdiutil attach -nobrowse -readonly -mountrandom "$TMP" "$TMP/out.dmg" 2>/dev/null | awk -F'\t' '/\/Volumes|\/private/ {print $NF}' | tail -1)" && [[ -n "$mnt" ]]; then
  check "it holds the app" '[[ -d "$mnt/Fake.app" ]]'
  check "and a link to /Applications" '[[ "$(readlink "$mnt/Applications")" == "/Applications" ]]'
  hdiutil detach -quiet "$mnt" || true
else
  fail "the .dmg mounts"
fi

# The rules.
code="$(grep -v '^\s*#' "$SCRIPT")"
# `open` as a command (a line's start, or after ; & | ( then do else),
# not as an argument such as `spctl --type open`.
check "nothing is opened (no 'open')" '! grep -qE "(^|[;&|(]|then|do|else)[[:space:]]*open[[:space:]]" <<<"$code"'
check "no password on a command line" '! grep -qE -- "--password|-p [^ ]*@|APPLE_PASSWORD|app-specific" <<<"$code"'
check "notarizing uses a Keychain profile" 'grep -q -- "--keychain-profile" <<<"$code"'
check "signing uses the hardened runtime" 'grep -q -- "--options runtime" <<<"$code"'
check "--notarize without an identity is refused" '! (LSKILLS_SIGN_IDENTITY= LSKILLS_NOTARY_PROFILE=x check_apple_settings 1 >/dev/null 2>&1)'
check "--notarize without a profile is refused" '! (LSKILLS_SIGN_IDENTITY="Developer ID Application: X" LSKILLS_NOTARY_PROFILE= check_apple_settings 1 >/dev/null 2>&1)'
check "no Apple settings and no --notarize: fine (ad-hoc)" '(LSKILLS_SIGN_IDENTITY= LSKILLS_NOTARY_PROFILE= check_apple_settings 0 >/dev/null 2>&1)'

# The owner's own build (OpenRouter) is never released.
printf '[package]\nname = "x"\nversion = "1.0.0"\n\n[features]\nopenrouter = []\n' > "$TMP/plain.toml"
printf '[package]\nname = "x"\nversion = "1.0.0"\n\n[features]\ndefault = ["openrouter"]\nopenrouter = []\n' > "$TMP/owner.toml"
check "the openrouter feature off by default: fine" '(check_no_owner_features "$TMP/plain.toml" 2>/dev/null)'
check "the openrouter feature on by default is refused" '! (check_no_owner_features "$TMP/owner.toml" 2>/dev/null)'
check "the real Cargo.toml has it off" '(check_no_owner_features "$REPO_ROOT/Cargo.toml" 2>/dev/null)'
printf 'binary\0https://openrouter.ai/api/v1\0' > "$TMP/owner-bin"
printf 'binary\0https://example.com\0' > "$TMP/plain-bin"
check "a binary with OpenRouter in it is refused" '! (check_binary_has_no_owner_features "$TMP/owner-bin" 2>/dev/null)'
check "a binary without it: fine" '(check_binary_has_no_owner_features "$TMP/plain-bin" 2>/dev/null)'
check "main checks before and after building" 'grep -q "check_no_owner_features \"\$root" <<<"$code" && grep -q "check_binary_has_no_owner_features \"\$target/release" <<<"$code"'
# The owner's own build: never notarized, never signed for others.
check "--owner-openrouter with --notarize is refused" '! (LSKILLS_SIGN_IDENTITY= parse_args --owner-openrouter --notarize 2>/dev/null)'
check "--owner-openrouter with a Developer ID is refused" '! (LSKILLS_SIGN_IDENTITY="Developer ID Application: X" parse_args --owner-openrouter 2>/dev/null)'
# His own Apple Development certificate (keychain-prompt.md): one identity
# from build to build, so his Keychain items stop asking. Not trusted on
# other Macs, so it signs nothing for others.
check "--owner-openrouter with an Apple Development identity is taken" '(LSKILLS_SIGN_IDENTITY="Apple Development: X (T)" parse_args --owner-openrouter && [[ "$owner" == 1 ]])'
check "--owner-openrouter with any other identity is refused" '! (LSKILLS_SIGN_IDENTITY="Mac Developer: X" parse_args --owner-openrouter 2>/dev/null)'
# How sign() calls codesign, with codesign stubbed (nothing is signed).
signed_with() { ( codesign() { printf "%s\n" "$*"; }; LSKILLS_SIGN_IDENTITY="$1" sign "$TMP/x.app" "$TMP/ent" ); }
check "Apple Development: hardened, entitlements, no timestamp server" '[[ "$(signed_with "Apple Development: X (T)")" == "--force --options runtime --timestamp=none --entitlements $TMP/ent --sign Apple Development: X (T) $TMP/x.app" ]]'
check "Developer ID: hardened, entitlements, timestamped" '[[ "$(signed_with "Developer ID Application: X (T)")" == "--force --options runtime --timestamp --entitlements $TMP/ent --sign Developer ID Application: X (T) $TMP/x.app" ]]'
check "no identity: ad-hoc" '[[ "$(signed_with "")" == "--force --entitlements $TMP/ent --sign - $TMP/x.app" ]]'
check "--owner-openrouter alone is taken" '(LSKILLS_SIGN_IDENTITY= parse_args --owner-openrouter && [[ "$owner" == 1 && "$notarize" == 0 ]])'
check "no options: the normal build" '(parse_args && [[ "$owner" == 0 && "$notarize" == 0 ]])'
check "an unknown option is refused" '! (parse_args --features 2>/dev/null)'
check "the owner build is named OWNER-openrouter" 'grep -q -- "-OWNER-openrouter.dmg" <<<"$code"'
check "the normal build still checks its binary" 'awk "/else/,/fi/" <<<"$code" | grep -q "check_binary_has_no_owner_features"'
check "the target folder follows CARGO_TARGET_DIR" '[[ "$(CARGO_TARGET_DIR=/x/t target_dir /r)" == "/x/t" && "$(CARGO_TARGET_DIR= target_dir /r)" == "/r/target" ]]'
check "the binary is taken from that folder" '! grep -q "\$root/target/release/" <<<"$code"'
# A build for testers needs a real feedback address; others don't.
printf 'pub const FEEDBACK_ADDRESS: &str = "feedback@example.invalid";\n' > "$TMP/placeholder.rs"
printf 'pub const FEEDBACK_ADDRESS: &str = "beta@robora.test";\n' > "$TMP/address.rs"
check "--notarize with the placeholder address is refused" '! (check_feedback_address 1 "$TMP/placeholder.rs" >/dev/null 2>&1)'
check "--notarize with no address line is refused" '! (check_feedback_address 1 "$TMP/Cargo.toml" >/dev/null 2>&1)'
check "--notarize with an address: fine" '(check_feedback_address 1 "$TMP/address.rs" >/dev/null 2>&1)'
check "no --notarize: the placeholder is fine" '(check_feedback_address 0 "$TMP/placeholder.rs" >/dev/null 2>&1)'
# The licences go into the bundle; a notices script that stops, stops it.
mkdir -p "$TMP/n.app/Contents/Resources"
printf 'import sys\nopen(sys.argv[1], "w").write("notices\\n")\n' > "$TMP/ok.py"
printf 'import sys\nsys.exit(1)\n' > "$TMP/stops.py"
printf 'import sys\nopen(sys.argv[1], "w").write("")\n' > "$TMP/empty.py"
check "the notices go into Contents/Resources/Licences.txt" '(write_notices "$TMP/ok.py" "$TMP/n.app" >/dev/null 2>&1) && [[ "$(cat "$TMP/n.app/Contents/Resources/Licences.txt")" == notices ]]'
check "a notices script that stops stops the release" '! (write_notices "$TMP/stops.py" "$TMP/n.app" >/dev/null 2>&1)'
check "an empty notices file stops the release" '! (write_notices "$TMP/empty.py" "$TMP/n.app" >/dev/null 2>&1)'
check "the release writes the notices into the bundle" 'grep -q "write_notices \"\$root/scripts/notices.py\" \"\$app\"" "$SCRIPT"'
check "the real src/feedback.rs has the line the check reads" '[[ -n "$(sed -n '"'"'s/^pub const FEEDBACK_ADDRESS: &str = "\(.*\)";$/\1/p'"'"' "$REPO_ROOT/src/feedback.rs")" ]]'

if ((fails)); then
  echo "$fails failed"
  exit 1
fi
echo "all passed"
